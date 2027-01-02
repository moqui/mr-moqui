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

//! Run one spec file in the entered execution context: rewrite it, evaluate it so its `spec()` and `feature()` calls
//! register, then drive `setupSpec`, each feature (each `where` row), and `cleanupSpec` from here, one script call
//! each, so timing, timeouts, `ec.message` errors and the state left between features are handled in one place.
//!
//! A client spec (`moqui test-client`, plans/archive/ClientTestHarness.md 4) runs the same way under a [`SpecHost`] and with no
//! execution context: the host's prelude gives the globals, `__moquiTestHost.call` reaches the host, and the host's
//! hooks take the place of the `ec.message` check and the context reset.

use std::cell::RefCell;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::object::to_plain_string;
use serde::{Deserialize, Serialize};

use super::rewrite::rewrite_spec;
use moqui_core::context::{Error, ExecutionContext, ExecutionContextFactory};

const PRELUDE: &str = include_str!("prelude.js");
const PRELUDE_NAME: &str = "moqui-test-prelude.js";
const ASSERT: &str = include_str!("assert.js");
const ASSERT_NAME: &str = "moqui-test-assert.js";
const SERVER_PRELUDE: &str = include_str!("server.js");
const SERVER_PRELUDE_NAME: &str = "moqui-test-server.js";
const HOST_PRELUDE_NAME: &str = "moqui-test-client.js";
/// The stack of a spec's own threads (`runOnThread`, `parallel`), declared to the script engine.
const SPEC_THREAD_STACK: usize = 8 * 1024 * 1024;

/// The mode a spec runs in when it is not the server's: the client of `moqui test-client`, in the host crate.
pub trait SpecHost: Send + Sync {
    /// JavaScript evaluated after the core prelude: the mode's globals.
    fn prelude(&self) -> &str;
    /// `__moquiTestHost.call(name, argsJson)`: one named call, JSON in and out, on the calling thread. An error is
    /// thrown in the script with its text.
    fn call(&self, name: &str, args: &str) -> Result<String, String>;
    /// After each case (`case`, its name as reported): problems that fail it (page problems), and files to attach
    /// (failure screenshots). `failed` when a block failed; a case whose problems are not allowed (`allow_problems`
    /// false) fails as well when there are any, so the host leaves its failure files then too.
    fn after_case(&self, case: &str, failed: bool, allow_problems: bool) -> CaseExtras;
    /// After each spec: close what it opened.
    fn after_spec(&self);
}

/// What [`SpecHost::after_case`] answers.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CaseExtras {
    /// Each fails the case unless the feature or spec has `allowPageProblems`; they are in the failure's details.
    pub problems: Vec<String>,
    /// Files the failure report and JUnit list.
    pub attachments: Vec<String>,
    /// Text the report prints after the case line and JUnit puts in the case's `system-out`, such as a load table.
    pub output: String,
}

thread_local! {
    /// The host of the spec or thread running here, for `__moquiTestHost.call`.
    static HOST: RefCell<Option<Arc<dyn SpecHost>>> = const { RefCell::new(None) };
}

/// The host set on this thread while it is held.
struct HostGuard {
    previous: Option<Arc<dyn SpecHost>>,
}

impl HostGuard {
    fn set(host: Option<Arc<dyn SpecHost>>) -> Self {
        Self {
            previous: HOST.with(|cell| cell.replace(host)),
        }
    }
}

impl Drop for HostGuard {
    fn drop(&mut self) {
        let previous = self.previous.take();
        HOST.with(|cell| *cell.borrow_mut() = previous);
    }
}

/// A spec file to run.
#[derive(Clone, Debug)]
pub struct SpecFile {
    /// The spec name, the file name without `.spec.js`.
    pub name: String,
    /// The file as reports show it, such as `mr-mantle/test/order/OrderToCashBasicFlow.spec.js`; stack traces name it.
    pub display: String,
    pub source: String,
}

/// Why a feature, or a spec phase, did not pass.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// `assertion` (a condition was false), `error` (a block threw), `messages` (`ec.message` errors were left), or
    /// `registration` (the file did not load, or a `spec()` or `feature()` is wrong).
    pub kind: String,
    /// The block that failed, such as `when` or `setupSpec`.
    pub block: String,
    /// The power-assert diagram, or the error.
    pub message: String,
    /// `file:line` of the failure in the spec file, when known.
    pub location: Option<String>,
    /// The stack of an error, for the full report.
    pub stack: String,
    /// The `ec.message` errors left by the feature and the data-check messages, for the report; for a client spec, the
    /// host's problems.
    pub details: Vec<String>,
    /// Files the host left for the failure, such as screenshots.
    pub attachments: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Outcome {
    Passed,
    Failed(Failure),
    /// `ignore: "reason"` on the feature.
    Ignored(String),
    /// Not run: a stepwise spec after a failure, a failed `setupSpec`, a `requires` this binary lacks, or a case
    /// whose failure only reports that a tool is not built in.
    Skipped(String),
}

/// One feature, or one `where` row of it.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CaseResult {
    pub name: String,
    pub outcome: Outcome,
    pub duration: Duration,
    /// The host's [`CaseExtras::output`] for the case; empty in a server spec.
    pub output: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct SpecResult {
    pub name: String,
    pub display: String,
    pub cases: Vec<CaseResult>,
    /// The file did not load, or `setupSpec` failed.
    pub setup_failure: Option<Failure>,
    pub cleanup_failure: Option<Failure>,
    pub duration: Duration,
}

impl SpecResult {
    pub fn failed(&self) -> bool {
        self.setup_failure.is_some()
            || self.cleanup_failure.is_some()
            || self.cases.iter().any(|case| matches!(case.outcome, Outcome::Failed(_)))
    }
}

/// What to run of a spec.
#[derive(Clone, Default)]
pub struct RunOptions {
    /// Run only the features whose name contains this text.
    pub feature_filter: Option<String>,
    /// The client host. With one, the spec runs outside any execution context: no `ec.message` check and no context
    /// reset, the host's hooks instead.
    pub host: Option<Arc<dyn SpecHost>>,
}

impl std::fmt::Debug for RunOptions {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RunOptions")
            .field("feature_filter", &self.feature_filter)
            .field("host", &self.host.is_some())
            .finish()
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Plan {
    errors: Vec<String>,
    spec: SpecPlan,
    cases: Vec<CasePlan>,
    /// `browser.runInPage(...)` at the top of a client spec. The test names are not known until the page runs.
    #[serde(default)]
    page_runs: Vec<PageRunPlan>,
}

#[derive(Deserialize)]
struct PageRunPlan {
    #[serde(default)]
    scripts: Vec<String>,
    #[serde(default)]
    styles: Vec<String>,
    test: String,
}

#[derive(Deserialize)]
struct PageRunBody {
    #[serde(default)]
    skipped: Option<String>,
    #[serde(default)]
    cases: Vec<PageCaseBody>,
}

#[derive(Deserialize)]
struct PageCaseBody {
    name: String,
    status: String,
    #[serde(default)]
    message: String,
    #[serde(default)]
    stack: String,
    #[serde(default)]
    ms: f64,
    #[serde(default)]
    kind: String,
    #[serde(default)]
    problems: Vec<String>,
    #[serde(default)]
    output: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SpecPlan {
    stepwise: bool,
    /// `spec({ server: false })`: the spec opens no server. Read by the client host from the source; kept on the
    /// plan so a later reader can see it without parsing again.
    #[serde(default)]
    #[allow(dead_code)]
    offline: bool,
    /// `spec({ database: false })`: mask `ec.entity`, `call`, and `screenTest` for this spec.
    #[serde(default)]
    database_free: bool,
    allow_message_errors: bool,
    #[serde(default)]
    allow_page_problems: bool,
    timeout: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CasePlan {
    name: String,
    ignore: Option<String>,
    /// Build features the feature needs (`requires: ["git"]`); a case missing one is skipped.
    #[serde(default)]
    requires: Vec<String>,
    timeout: Option<f64>,
    allow_message_errors: bool,
    #[serde(default)]
    allow_page_problems: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ScriptFailure {
    kind: String,
    block: String,
    message: String,
    line: Option<u32>,
    #[serde(default)]
    stack: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BlockResult {
    failure: Option<ScriptFailure>,
    data_errors: Vec<String>,
}

/// The reason of a feature that did not run since its spec's `setupSpec` failed, whose own failure is the spec's.
pub const SETUP_FAILED: &str = "setupSpec failed";

/// Run a spec in the execution context entered on this thread, or under `options.host` with none. `on_case` hears
/// each feature as it finishes.
///
/// The context is the spec's own: the effective time, the login and the authorization the spec leaves are reset
/// after it. A host closes what the spec opened in [`SpecHost::after_spec`].
pub fn run_spec(spec: &SpecFile, options: &RunOptions, on_case: &mut dyn FnMut(&CaseResult)) -> SpecResult {
    // what the files before left does not take this one's room
    moqui_core::script::renew_spec_runtime();
    // the spec's registration, setupSpec, features and cleanupSpec are runs of their own that share the file's objects
    // (a stream setupSpec opened, a client): under quickjs-oxide they are let go once, when the spec ends, not at the
    // end of each run (dropped last, after `finish`)
    let _objects = moqui_core::script::ReleaseScope::enter();
    let host = options.host.clone();
    let _host = HostGuard::set(host.clone());
    let finish_host = || match &host {
        Some(host) => {
            host.after_spec();
            moqui_core::script::clear_context_stack();
        }
        None => {
            // The mask lives on the thread's engine. Put ec.entity, call and screenTest back before the next spec.
            let _ = moqui_core::script::eval_named_value("__moquiTest.restoreDatabase()", PRELUDE_NAME);
            reset_context();
        }
    };
    let finish = || {
        // the process properties the spec changed (setProperty, withProperty), if cleanupSpec did not put them back
        let _ = moqui_core::script::eval_named_value("__moquiTest.restoreProperties()", PRELUDE_NAME);
        finish_host();
    };
    let started = Instant::now();
    let mut result = SpecResult {
        name: spec.name.clone(),
        display: spec.display.clone(),
        cases: Vec::new(),
        setup_failure: None,
        cleanup_failure: None,
        duration: Duration::ZERO,
    };
    let plan = match load(spec, host.as_deref()) {
        Ok(plan) => plan,
        Err(failure) => {
            result.setup_failure = Some(*failure);
            finish();
            result.duration = started.elapsed();
            return result;
        }
    };
    let setup = block(
        spec,
        "__moquiTest.runSpecPhase('setupSpec')",
        plan.spec.timeout,
        "setupSpec",
    );
    clear_messages();
    // A setupSpec that only reports a missing tool does not fail the spec. The cases are skipped with that reason
    // and cleanupSpec still runs. A skip is not an earlier failure, so a stepwise spec keeps going after one.
    let mut skip_rest = None;
    match setup {
        Ok(()) => {}
        Err(failure) if failure.kind == "skipped" => skip_rest = Some(failure.message),
        Err(failure) => match absent_tool_reason(&failure) {
            Some(reason) => skip_rest = Some(reason),
            None => {
                result.setup_failure = Some(*failure);
                skip_rest = Some(SETUP_FAILED.to_string());
            }
        },
    }
    for (index, case) in plan.cases.iter().enumerate() {
        if let Some(filter) = &options.feature_filter {
            if !case.name.contains(filter.as_str()) {
                continue;
            }
        }
        let case_started = Instant::now();
        let missing: Vec<&str> = case
            .requires
            .iter()
            .map(String::as_str)
            .filter(|feature| !moqui_core::build_info::has_feature(feature))
            .collect();
        let mut output = String::new();
        let mut outcome = if let Some(reason) = &skip_rest {
            Outcome::Skipped(reason.clone())
        } else if !missing.is_empty() {
            Outcome::Skipped(requires_skip_reason(&missing.join(", ")))
        } else if let Some(reason) = &case.ignore {
            Outcome::Ignored(reason.clone())
        } else {
            let timeout = case.timeout.or(plan.spec.timeout);
            let ran = block(spec, &format!("__moquiTest.runCase({index})"), timeout, "feature");
            match &host {
                Some(host) => {
                    let allow = case.allow_page_problems || plan.spec.allow_page_problems;
                    let (outcome, text) = client_outcome(ran, host.as_ref(), &case.name, allow);
                    output = text;
                    outcome
                }
                None => {
                    let errors = take_message_errors();
                    let allow = case.allow_message_errors || plan.spec.allow_message_errors;
                    match ran {
                        Ok(()) if errors.is_empty() || allow => Outcome::Passed,
                        Ok(()) => Outcome::Failed(Failure {
                            kind: "messages".to_string(),
                            block: "feature".to_string(),
                            message: format!("the feature left {} error message(s) in ec.message", errors.len()),
                            location: None,
                            stack: String::new(),
                            details: errors,
                            attachments: Vec::new(),
                        }),
                        Err(failure) if failure.kind == "skipped" => Outcome::Skipped(failure.message),
                        Err(mut failure) => {
                            failure.details.extend(errors);
                            Outcome::Failed(*failure)
                        }
                    }
                }
            }
        };
        // A case that ran and failed only because a tool is absent is skipped, the same as `requires`. Checked
        // before the stepwise rule, so the later features of a stepwise spec still run.
        let absent = match &outcome {
            Outcome::Failed(failure) => absent_tool_reason(failure),
            _ => None,
        };
        if let Some(reason) = absent {
            outcome = Outcome::Skipped(reason);
        }
        if plan.spec.stepwise && matches!(outcome, Outcome::Failed(_)) {
            skip_rest = Some("an earlier feature of this stepwise spec failed".to_string());
        }
        let case_result = CaseResult {
            name: case.name.clone(),
            outcome,
            duration: case_started.elapsed(),
            output,
        };
        on_case(&case_result);
        result.cases.push(case_result);
    }
    if !plan.page_runs.is_empty() {
        match &host {
            Some(host) => {
                for page_run in &plan.page_runs {
                    emit_page_run(
                        host.as_ref(),
                        page_run,
                        plan.spec.timeout,
                        options.feature_filter.as_deref(),
                        &mut result,
                        on_case,
                    );
                }
            }
            None => {
                let case_result = failed_page_case(
                    "in-page",
                    "error",
                    "runInPage is a client spec call".to_string(),
                    String::new(),
                    Vec::new(),
                    String::new(),
                    Duration::ZERO,
                );
                on_case(&case_result);
                result.cases.push(case_result);
            }
        }
    }
    if let Err(failure) = block(
        spec,
        "__moquiTest.runSpecPhase('cleanupSpec')",
        plan.spec.timeout,
        "cleanupSpec",
    ) {
        let skipped = if failure.kind == "skipped" {
            Some(failure.message.clone())
        } else {
            absent_tool_reason(&failure)
        };
        if let Some(reason) = skipped {
            let case_result = CaseResult {
                name: "cleanupSpec".to_string(),
                outcome: Outcome::Skipped(reason),
                duration: Duration::ZERO,
                output: String::new(),
            };
            on_case(&case_result);
            result.cases.push(case_result);
        } else {
            result.cleanup_failure = Some(*failure);
        }
    }
    finish();
    result.duration = started.elapsed();
    heap_log(&spec.name);
    result
}

/// With `MOQUI_SCRIPT_HEAP_LOG` set, a line of this thread's quickjs-oxide heaps appended to that file after each spec.
fn heap_log(spec: &str) {
    let path = moqui_lib::env::get_prop_or_env("MOQUI_SCRIPT_HEAP_LOG");
    if path.is_empty() {
        return;
    }
    let line = moqui_core::script::oxide_heap_line();
    if line.is_empty() {
        return;
    }
    use std::io::Write;
    if let Ok(mut file) = std::fs::OpenOptions::new().create(true).append(true).open(&path) {
        let _ = writeln!(file, "{} {spec} {line}", std::process::id());
    }
}

/// Run one `browser.runInPage` and emit each of its `test()` calls. The spec itself is not a case.
fn emit_page_run(
    host: &dyn SpecHost,
    page_run: &PageRunPlan,
    spec_timeout: Option<f64>,
    feature_filter: Option<&str>,
    result: &mut SpecResult,
    on_case: &mut dyn FnMut(&CaseResult),
) {
    let args = serde_json::json!({
        "scripts": page_run.scripts,
        "styles": page_run.styles,
        "test": page_run.test,
        "filter": feature_filter,
        "timeout": spec_timeout,
    });
    let body = match host.call("browser.runInPage", &args.to_string()) {
        Ok(body) => body,
        Err(err) => {
            let case_result = failed_page_case(
                "in-page",
                "error",
                err,
                String::new(),
                Vec::new(),
                String::new(),
                Duration::ZERO,
            );
            on_case(&case_result);
            result.cases.push(case_result);
            return;
        }
    };
    let parsed: PageRunBody = match serde_json::from_str(&body) {
        Ok(parsed) => parsed,
        Err(err) => {
            let case_result = failed_page_case(
                "in-page",
                "error",
                format!("the page run did not read: {err}"),
                String::new(),
                Vec::new(),
                String::new(),
                Duration::ZERO,
            );
            on_case(&case_result);
            result.cases.push(case_result);
            return;
        }
    };
    if let Some(reason) = parsed.skipped {
        let case_result = CaseResult {
            name: "in-page".to_string(),
            outcome: Outcome::Skipped(format!("no browser: {reason}")),
            duration: Duration::ZERO,
            output: String::new(),
        };
        on_case(&case_result);
        result.cases.push(case_result);
        return;
    }
    if parsed.cases.is_empty() && feature_filter.is_none() {
        let case_result = failed_page_case(
            "in-page",
            "error",
            format!("{} registered no tests", page_run.test),
            String::new(),
            Vec::new(),
            String::new(),
            Duration::ZERO,
        );
        on_case(&case_result);
        result.cases.push(case_result);
        return;
    }
    for case in parsed.cases {
        let duration = Duration::from_secs_f64((case.ms / 1000.0).max(0.0));
        let case_result = if case.status == "passed" {
            CaseResult {
                name: case.name,
                outcome: Outcome::Passed,
                duration,
                output: case.output,
            }
        } else if case.status == "skipped" {
            CaseResult {
                name: case.name,
                outcome: Outcome::Skipped(case.message),
                duration,
                output: case.output,
            }
        } else {
            failed_page_case(
                &case.name,
                if case.kind.is_empty() { "error" } else { &case.kind },
                case.message,
                case.stack,
                case.problems,
                case.output,
                duration,
            )
        };
        on_case(&case_result);
        result.cases.push(case_result);
    }
}

fn failed_page_case(
    name: &str,
    kind: &str,
    message: String,
    stack: String,
    problems: Vec<String>,
    output: String,
    duration: Duration,
) -> CaseResult {
    CaseResult {
        name: name.to_string(),
        outcome: Outcome::Failed(Failure {
            kind: kind.to_string(),
            block: "test".to_string(),
            message,
            location: None,
            stack,
            details: problems,
            attachments: Vec::new(),
        }),
        duration,
        output,
    }
}

/// A client case's outcome: a skip, the block's failure with the host's problems and attachments, or the problems
/// alone failing a case that passed unless they are allowed; with the host's output for the case.
fn client_outcome(
    ran: Result<(), Box<Failure>>,
    host: &dyn SpecHost,
    case: &str,
    allow_problems: bool,
) -> (Outcome, String) {
    match ran {
        Err(failure) if failure.kind == "skipped" => {
            // a skipped case does not fail on what its pages reported
            let extras = host.after_case(case, false, true);
            (Outcome::Skipped(failure.message), extras.output)
        }
        Err(mut failure) => {
            let extras = host.after_case(case, true, allow_problems);
            failure.details.extend(extras.problems);
            failure.attachments.extend(extras.attachments);
            (Outcome::Failed(*failure), extras.output)
        }
        Ok(()) => {
            let extras = host.after_case(case, false, allow_problems);
            if extras.problems.is_empty() || allow_problems {
                return (Outcome::Passed, extras.output);
            }
            let outcome = Outcome::Failed(Failure {
                kind: "problems".to_string(),
                block: "feature".to_string(),
                message: format!("the feature left {} page problem(s)", extras.problems.len()),
                location: None,
                stack: String::new(),
                details: extras.problems,
                attachments: extras.attachments,
            });
            (outcome, extras.output)
        }
    }
}

/// The `dependsOn` names of a spec, read from its `spec({ dependsOn: [...] })` call without running it.
pub fn spec_depends_on(source: &str) -> Vec<String> {
    super::rewrite::spec_depends_on(source)
}

/// [`super::rewrite::spec_offline`].
pub fn spec_offline(source: &str) -> bool {
    super::rewrite::spec_offline(source)
}

/// [`super::rewrite::spec_database_free`].
pub fn spec_database_free(source: &str) -> bool {
    super::rewrite::spec_database_free(source)
}

/// The features a spec `requires` (`spec({ requires: ['git'] })`) that this build leaves out
/// ([`moqui_core::build_info::has_feature`]). A spec with any is skipped, not run.
pub fn spec_missing_features(source: &str) -> Vec<String> {
    super::rewrite::spec_requires(source)
        .into_iter()
        .filter(|feature| !moqui_core::build_info::has_feature(feature))
        .collect()
}

fn requires_skip_reason(features: &str) -> String {
    format!("requires {features}, not built into this binary (moqui version)")
}

/// Feature names a missing-tool message may name. A token that is not one of these, such as the last part of a URL,
/// is not treated as a feature.
const TOOL_FEATURES: &[&str] = &[
    "axum",
    "cluster-tls",
    "embedded-postgres",
    "git",
    "http",
    "image",
    "imap",
    "inbound-smtp",
    "mail",
    "mysql",
    "pdf",
    "postgres",
    "print",
    "smtp",
    "ssh",
    "sso",
    "xlsx",
];

/// The feature a failure reports as absent, from the service message, a `git://` scheme error, or the print client's
/// message. `None` when the text is an ordinary assertion.
fn missing_tool(text: &str) -> Option<&'static str> {
    if text.contains("scheme git is not supported") || text.contains("git resources are not installed") {
        return Some("git");
    }
    if text.contains("Network printing support not installed") {
        return Some("print");
    }
    named_not_built(text).or_else(|| http_not_built(text).then_some("http"))
}

/// The start of the message of a PDF render on a host with no Chromium: `moqui_core::screen::PDF_UNAVAILABLE`, or the
/// reason the host's Chromium search gave (`moqui-host` chromium.rs).
const PDF_UNAVAILABLE_PREFIX: &str = "PDF is not available:";

/// The line of `text` that says PDF is not available, from its start: no Chromium on this machine, a missing binary
/// rather than a missing build feature, so it is its own skip reason. `None` when the text does not say so.
fn pdf_unavailable(text: &str) -> Option<String> {
    let start = text.find(PDF_UNAVAILABLE_PREFIX)?;
    let line = text[start..].lines().next().unwrap_or_default();
    Some(line.trim_end().trim_end_matches('"').to_string())
}

/// Why a failure is a skip, when it failed only because a tool is absent: a build feature ([`missing_tool`]) or
/// Chromium for PDF ([`pdf_unavailable`]).
fn absent_tool_reason(failure: &Failure) -> Option<String> {
    let texts = || {
        [failure.message.as_str(), failure.stack.as_str()]
            .into_iter()
            .chain(failure.details.iter().map(String::as_str))
    };
    texts()
        .find_map(missing_tool)
        .map(requires_skip_reason)
        .or_else(|| texts().find_map(pdf_unavailable))
}

/// `{name} is not built into this host`, or `({name}) is not built into this host`. An HTTP line is left for
/// [`http_not_built`]: its URL's last token is not a feature name.
fn named_not_built(text: &str) -> Option<&'static str> {
    let marker = " is not built into this host";
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(marker) {
        let line = before.rsplit_once('\n').map_or(before, |(_, line)| line);
        if !http_head(line.trim_start()) {
            let trimmed = before.trim_end_matches(')');
            let start = trimmed
                .char_indices()
                .rev()
                .find(|(_, ch)| !is_feature_char(*ch))
                .map_or(0, |(index, ch)| index + ch.len_utf8());
            let name = &trimmed[start..];
            if let Some(feature) = TOOL_FEATURES.iter().copied().find(|feature| *feature == name) {
                return Some(feature);
            }
        }
        rest = after;
    }
    None
}

/// `HTTP {method} {url} is not built into this host` (outbound.rs).
fn http_not_built(text: &str) -> bool {
    let marker = " is not built into this host";
    let mut rest = text;
    while let Some((before, after)) = rest.split_once(marker) {
        let line = before.rsplit_once('\n').map_or(before, |(_, line)| line);
        if http_head(line.trim_start()) {
            return true;
        }
        rest = after;
    }
    false
}

fn http_head(head: &str) -> bool {
    let mut parts = head.split_whitespace();
    parts.next() == Some("HTTP") && parts.next().is_some() && parts.next().is_some()
}

fn is_feature_char(ch: char) -> bool {
    ch.is_ascii_lowercase() || ch.is_ascii_digit() || ch == '-' || ch == '_'
}

fn registration(message: impl Into<String>) -> Box<Failure> {
    Box::new(Failure {
        kind: "registration".to_string(),
        block: "load".to_string(),
        message: message.into(),
        location: None,
        stack: String::new(),
        details: Vec::new(),
        attachments: Vec::new(),
    })
}

fn load(spec: &SpecFile, host: Option<&dyn SpecHost>) -> Result<Plan, Box<Failure>> {
    moqui_core::script::clear_context_stack();
    install_prelude_for(host).map_err(|err| registration(format!("the test prelude did not load: {err}")))?;
    let rewritten = rewrite_spec(&spec.source).map_err(|err| registration(format!("{}: {err}", spec.display)))?;
    let file = serde_json::to_string(&spec.display).unwrap_or_default();
    moqui_core::script::eval_named_value(&format!("__moquiTest.reset({file})"), PRELUDE_NAME)
        .map_err(|err| registration(err.to_string()))?;
    // The wrapper opens on the file's first line, so a line in an error is the file's.
    let wrapped = format!("(function(){{{}\n}})();", rewritten.source);
    moqui_core::script::eval_named_value(&wrapped, &spec.display).map_err(|err| registration(err.to_string()))?;
    let conditions = serde_json::to_string(&rewritten.conditions).unwrap_or_else(|_| "[]".to_string());
    moqui_core::script::eval_named_value(&format!("__moquiTest.setConditions({conditions})"), PRELUDE_NAME)
        .map_err(|err| registration(err.to_string()))?;
    let plan = moqui_core::script::eval_named_value("__moquiTest.plan()", PRELUDE_NAME)
        .map_err(|err| registration(err.to_string()))?;
    let plan: Plan = serde_json::from_str(&to_plain_string(&plan))
        .map_err(|err| registration(format!("the spec plan did not read: {err}")))?;
    if !plan.errors.is_empty() {
        return Err(registration(plan.errors.join("\n")));
    }
    // After the file has registered, before setupSpec and the features. A client spec has no ec.
    if host.is_none() && plan.spec.database_free {
        moqui_core::script::eval_named_value("__moquiTest.denyDatabase()", PRELUDE_NAME)
            .map_err(|err| registration(err.to_string()))?;
    }
    Ok(plan)
}

/// The prelude and the host calls it uses, in this thread's outermost engine, with the server helpers. The agent specs
/// ([`super::agents`]) take its helpers too.
pub fn install_prelude() -> Result<(), Error> {
    install_prelude_for(None)
}

/// The core prelude and the host calls, then the mode's globals: the host's prelude, or the server helpers.
fn install_prelude_for(host: Option<&dyn SpecHost>) -> Result<(), Error> {
    moqui_core::script::eval_named_value(PRELUDE, PRELUDE_NAME)?;
    moqui_core::script::eval_named_value(ASSERT, ASSERT_NAME)?;
    // a plain set of a global goes through the context stack's names, which take only data: it is defined
    moqui_core::script::install_spec_global("__moquiTestHost", &super::host::TEST_HOST)?;
    match host {
        Some(host) => moqui_core::script::eval_named_value(host.prelude(), HOST_PRELUDE_NAME)?,
        None => moqui_core::script::eval_named_value(SERVER_PRELUDE, SERVER_PRELUDE_NAME)?,
    };
    Ok(())
}

/// Run one block call and read its result. The deadline, when given, stops a block that runs too long.
fn block(spec: &SpecFile, call: &str, timeout_seconds: Option<f64>, block_name: &str) -> Result<(), Box<Failure>> {
    let _deadline = timeout_seconds
        .filter(|seconds| *seconds > 0.0)
        .map(|seconds| moqui_core::script::DeadlineGuard::new(Some(Duration::from_secs_f64(seconds))));
    let value = moqui_core::script::eval_named_value(call, PRELUDE_NAME).map_err(|err| {
        Box::new(Failure {
            kind: "error".to_string(),
            block: block_name.to_string(),
            message: err.to_string(),
            location: None,
            stack: String::new(),
            details: Vec::new(),
            attachments: Vec::new(),
        })
    })?;
    let parsed: BlockResult = serde_json::from_str(&to_plain_string(&value)).map_err(|err| {
        Box::new(Failure {
            kind: "error".to_string(),
            block: block_name.to_string(),
            message: format!("the block result did not read: {err}"),
            location: None,
            stack: String::new(),
            details: Vec::new(),
            attachments: Vec::new(),
        })
    })?;
    match parsed.failure {
        None => Ok(()),
        Some(failure) => Err(Box::new(Failure {
            kind: failure.kind,
            block: failure.block,
            message: failure.message.replace(PRELUDE_NAME, "harness"),
            location: failure.line.map(|line| format!("{}:{line}", spec.display)),
            stack: failure.stack,
            details: parsed
                .data_errors
                .into_iter()
                .map(|error| format!("data check: {error}"))
                .collect(),
            attachments: Vec::new(),
        })),
    }
}

fn take_message_errors() -> Vec<String> {
    ExecutionContext::with_current(|ec| {
        let errors = ec.message().errors().to_vec();
        ec.message().clear();
        errors
    })
    .unwrap_or_default()
}

fn clear_messages() {
    ExecutionContext::with_current(|ec| ec.message().clear());
}

/// What a spec leaves on its context does not reach the next: the effective time, the login, a script's
/// `disableAuthz`, messages and queued async work.
fn reset_context() {
    ExecutionContext::with_current(|ec| {
        ec.set_effective_time(None);
        ec.script_enable_authz();
        ec.message().clear();
    });
    if let Err(err) = moqui_core::user::logout() {
        tracing::debug!("logout after a spec: {err}");
    }
    let factory = ExecutionContext::with_current(|ec| Arc::clone(ec.factory()));
    if let Some(factory) = factory {
        if !factory.wait_worker_pool_empty(50) {
            tracing::warn!("Async service work is still running 5 seconds after the spec");
        }
    }
    moqui_core::script::clear_context_stack();
}

/// The client host set on this thread, for `__moquiTestHost.call` ([`super::host`]).
pub(super) fn current_host() -> Option<Arc<dyn SpecHost>> {
    HOST.with(|cell| cell.borrow().clone())
}

/// Run a function of a client spec on a thread of its own: an engine with the core prelude and `host`'s, no execution
/// context, and `source` (a function's text) called with the items of `args_json` (a JSON array). The thread answers
/// the function's value as JSON, or the error. The client's `parallel` and `load` run their users this way, so the
/// function cannot use the spec file's variables.
///
/// # Errors
///
/// Returns an error when the thread does not start.
pub fn run_on_thread(
    host: Arc<dyn SpecHost>,
    name: &str,
    source: &str,
    args_json: &str,
) -> std::io::Result<std::thread::JoinHandle<Result<String, String>>> {
    let source = source.to_string();
    let args_json = args_json.to_string();
    moqui_core::script::spawn_script_thread(name.to_string(), SPEC_THREAD_STACK, move || {
        let _host = HostGuard::set(Some(Arc::clone(&host)));
        moqui_core::script::clear_context_stack();
        let body = || -> Result<String, Error> {
            install_prelude_for(Some(&*host))?;
            let code = format!("JSON.stringify((({source}))(...({args_json})) ?? null)");
            let value = moqui_core::script::eval_named_value(&code, "thread")?;
            Ok(to_plain_string(&value))
        };
        let out = body().map_err(|err| err.to_string());
        moqui_core::script::clear_context_stack();
        out
    })
}

/// What a thread's engine runs once its body is entered: [`run_script_on_thread`]'s work.
pub type ThreadBody<'a> = Box<dyn FnOnce() -> Result<String, String> + 'a>;

/// Runs a thread's body inside what the caller sets up on the thread, such as an entered ExecutionContext with a
/// user logged in (a load run in a server, plans/archive/LoadRunner.md section 6), and answers the body's answer.
pub type AroundThread = Box<dyn for<'a> FnOnce(ThreadBody<'a>) -> Result<String, String> + Send>;

/// A script file for [`run_script_on_thread`]: its text, and the name an error gives for it.
pub struct ScriptFile {
    pub display: String,
    pub source: String,
}

/// What [`run_script_on_thread`] evaluates, in order, after the preludes.
#[derive(Default)]
pub struct ScriptThread {
    /// The thread's name.
    pub name: String,
    /// JavaScript evaluated before the file, such as the state the file's top level reads.
    pub before: String,
    /// The file, evaluated whole inside a function, so that its top-level names are its own and the functions it
    /// registers keep them.
    pub file: Option<ScriptFile>,
    /// A function's text, called with the items of `args_json` (a JSON array) once the file has run.
    pub call: String,
    pub args_json: String,
    /// JavaScript evaluated last, whether the file and the call answered or threw, such as closing what the
    /// preludes opened; an error in it is logged, and the thread's answer stays the call's.
    pub after: String,
    /// With an ExecutionContext to enter on the thread, the wrapper that enters it around the body; without, the
    /// thread has no context, as [`run_on_thread`]'s.
    pub around: Option<AroundThread>,
}

/// Run a script on a thread of its own (plans/archive/LoadRunner.md section 5, a load script's users): an engine with the
/// core prelude and `host`'s, then [`ScriptThread::before`], the file, and the call. The thread answers the call's
/// value as JSON, or the error, which names the file and line for an error in the file.
///
/// # Errors
///
/// Returns an error when the thread does not start.
pub fn run_script_on_thread(
    host: Arc<dyn SpecHost>,
    script: ScriptThread,
) -> std::io::Result<std::thread::JoinHandle<Result<String, String>>> {
    let ScriptThread {
        name,
        before,
        file,
        call,
        args_json,
        after,
        around,
    } = script;
    moqui_core::script::spawn_script_thread(name, SPEC_THREAD_STACK, move || {
        let _host = HostGuard::set(Some(Arc::clone(&host)));
        let body: ThreadBody<'_> = Box::new(move || {
            moqui_core::script::clear_context_stack();
            let run = || -> Result<String, Error> {
                install_prelude_for(Some(&*host))?;
                if !before.is_empty() {
                    // its value is not read: it may be an object, such as `globalThis`, that does not convert
                    moqui_core::script::eval_named_value(&format!("{before}\n;null"), "thread")?;
                }
                if let Some(file) = &file {
                    // The wrapper opens on the file's first line, so a line in an error is the file's.
                    let wrapped = format!("(function(){{{}\n}})();", file.source);
                    moqui_core::script::eval_named_value(&wrapped, &file.display)?;
                }
                let code = format!("JSON.stringify((({call}))(...({args_json})) ?? null)");
                let value = moqui_core::script::eval_named_value(&code, "thread")?;
                Ok(to_plain_string(&value))
            };
            let out = run().map_err(|err| err.to_string());
            if !after.is_empty() {
                if let Err(err) = moqui_core::script::eval_named_value(&format!("{after}\n;null"), "thread") {
                    tracing::warn!("after a script thread: {err}");
                }
            }
            moqui_core::script::clear_context_stack();
            out
        });
        match around {
            Some(around) => around(body),
            None => body(),
        }
    })
}

/// `__moquiTestHost.parallel` ([`super::host`]): the function source on `count` threads, each with its own execution
/// context and engine; `{results, errors}` as JSON.
pub(super) fn run_parallel(
    factory: &Arc<ExecutionContextFactory>,
    count: u32,
    source: &str,
    args: &str,
    transaction: bool,
    timeout: Duration,
) -> String {
    let (sender, receiver) = std::sync::mpsc::channel();
    for thread_num in 0..count {
        let factory = Arc::clone(factory);
        let thread_sender = sender.clone();
        let source = source.to_string();
        let args = args.to_string();
        let spawned = moqui_core::script::spawn_script_thread(
            format!("moqui-test-parallel-{thread_num}"),
            SPEC_THREAD_STACK,
            move || {
                let out = run_thread(&factory, thread_num, &source, &args, transaction);
                let _ = thread_sender.send((thread_num, out));
            },
        );
        if let Err(err) = spawned {
            let _ = sender.send((thread_num, Err(format!("thread {thread_num} did not start: {err}"))));
        }
    }
    drop(sender);
    let deadline = Instant::now() + timeout;
    let mut results: Vec<Option<serde_json::Value>> = vec![None; count as usize];
    let mut errors = Vec::new();
    for _ in 0..count {
        let left = deadline.saturating_duration_since(Instant::now());
        match receiver.recv_timeout(left) {
            Ok((thread_num, Ok(json))) => {
                results[thread_num as usize] = Some(serde_json::from_str(&json).unwrap_or(serde_json::Value::Null));
            }
            Ok((thread_num, Err(err))) => errors.push(format!("thread {thread_num}: {err}")),
            Err(_) => {
                errors.push(format!("threads still running after {}s", timeout.as_secs()));
                break;
            }
        }
    }
    serde_json::json!({
        "results": results.into_iter().map(|result| result.unwrap_or(serde_json::Value::Null)).collect::<Vec<_>>(),
        "errors": errors,
    })
    .to_string()
}

fn run_thread(
    factory: &Arc<ExecutionContextFactory>,
    thread_num: u32,
    source: &str,
    args: &str,
    transaction: bool,
) -> Result<String, String> {
    let context = factory.new_spec_context();
    let _entered = context.enter();
    moqui_core::script::clear_context_stack();
    let body = || -> Result<String, moqui_lib::error::Error> {
        install_prelude()?;
        let code = format!("JSON.stringify((({source}))({thread_num}, {args}) ?? null)");
        let value = moqui_core::script::eval_named_value(&code, "parallel")?;
        Ok(to_plain_string(&value))
    };
    let out = if transaction {
        match factory.entity() {
            Some(facade) => match facade.default_transactions().ok() {
                Some(transactions) => {
                    transactions.run(moqui_core::transaction::TransactionAttribute::UseOrBegin, None, body)
                }
                None => body(),
            },
            None => body(),
        }
    } else {
        body()
    };
    let out = out.map_err(|err| err.to_string());
    // A thread's own messages are its errors, as a service call's would be.
    let errors = context.message().errors().to_vec();
    if !errors.is_empty() && out.is_ok() {
        return Err(errors.join("; "));
    }
    if let Err(err) = moqui_core::user::logout() {
        tracing::debug!("logout after a parallel thread: {err}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{missing_tool, pdf_unavailable};

    #[test]
    fn a_missing_tool_message_names_its_feature() {
        assert_eq!(
            missing_tool("service org.moqui.git.GitServices.init#GitRepository: git is not built into this host"),
            Some("git")
        );
        assert_eq!(
            missing_tool("the OAuth sign-in of mail accounts (imap) is not built into this host"),
            Some("imap")
        );
        assert_eq!(missing_tool("xlsx is not built into this host"), Some("xlsx"));
        assert_eq!(
            missing_tool("cluster peer ssh://peer is reached over SSH and ssh is not built into this host"),
            Some("ssh")
        );
        assert_eq!(
            missing_tool("HTTP GET https://example.com/git is not built into this host"),
            Some("http")
        );
        assert_eq!(
            missing_tool("scheme git is not supported for location git://example-wiki/page.md"),
            Some("git")
        );
        assert_eq!(
            missing_tool("git resources are not installed (resource-reference scheme=\"git\" in the conf)"),
            Some("git")
        );
        assert_eq!(
            missing_tool("Network printing support not installed (no print client in this build)"),
            Some("print")
        );
    }

    #[test]
    fn an_ordinary_failure_is_not_a_missing_tool() {
        let dump = "spaceList == [\"KB\"]\n|\n| false\n[\"KB\"]";
        assert_eq!(missing_tool(dump), None);
        assert_eq!(missing_tool("render mode html is not supported"), None);
        assert_eq!(missing_tool("the entity facade is not installed"), None);
        assert_eq!(missing_tool("SSO is not available in this build"), None);
    }

    #[test]
    fn a_dump_that_quotes_the_tool_message_names_that_tool() {
        let dump = "imported.errors == \"\"\n|\n| \"service import: imap is not built into this host\"\nfalse";
        assert_eq!(missing_tool(dump), Some("imap"));
        let both = "HTTP GET https://example.com/git is not built into this host\ngit is not built into this host";
        assert_eq!(missing_tool(both), Some("git"));
    }

    #[test]
    fn pdf_with_no_chromium_is_its_own_reason() {
        assert_eq!(
            pdf_unavailable(&format!(
                "Error rendering screen\n{}\n    at render",
                moqui_core::screen::PDF_UNAVAILABLE
            )),
            Some(moqui_core::screen::PDF_UNAVAILABLE.to_string())
        );
        let quoted =
            "out.errors == \"\"\n|\n| \"PDF is not available: screen-facade/pdf@chromium-path names /nowhere, which is not a file\"";
        assert_eq!(
            pdf_unavailable(quoted).as_deref(),
            Some("PDF is not available: screen-facade/pdf@chromium-path names /nowhere, which is not a file")
        );
        assert_eq!(missing_tool(moqui_core::screen::PDF_UNAVAILABLE), None);
        assert_eq!(pdf_unavailable("pdf.magic == \"%PDF\"\n|\nfalse"), None);
    }
}
