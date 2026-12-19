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

//! XML actions. One cached script per action XML text. Names in that script are bare.

use std::sync::{mpsc, Mutex, OnceLock};
use std::time::Instant;

use moqui_lib::node::MNode;
use moqui_lib::sync::lock;

use super::run::{DeadlineGuard, DEADLINE};
use super::runtime::ScriptText;
use crate::built_in::framework_text;
use crate::context::Error;

/// The text of `TemplateSupport.js` and of `XmlActions.js`, as the binary has them.
pub(super) fn macro_modules() -> Result<(&'static str, &'static str), Error> {
    Ok((
        framework_text("template/TemplateSupport.js")?,
        framework_text("template/XmlActions.js")?,
    ))
}

/// Set this to add a comment naming the XML element before each generated statement. The value `dump` also prints
/// each generated script to stderr, with line numbers as an error's `eval_script:LINE` has them.
const DEBUG_ENV: &str = "MOQUI_ACTIONS_DEBUG";

/// The generated scripts kept, and the XML and script text they may add up to.
const MAX_CACHED_SCRIPTS: usize = 4096;
const MAX_CACHED_SCRIPT_BYTES: usize = 32 * 1024 * 1024;

type Generated = Mutex<super::bounded::BoundedMap<String, Prepared>>;

/// An action text made ready to run: its generated script, and its plan when it is only simple sets.
#[derive(Clone)]
struct Prepared {
    script: ScriptText,
    plan: Option<std::sync::Arc<set::SetPlan>>,
}

/// The script generated for each action XML text, for every thread: generation is a function of the text alone.
fn generated_scripts() -> &'static Generated {
    static SCRIPTS: OnceLock<Generated> = OnceLock::new();
    SCRIPTS.get_or_init(|| {
        Mutex::new(super::bounded::BoundedMap::with_bytes(
            MAX_CACHED_SCRIPTS,
            MAX_CACHED_SCRIPT_BYTES,
        ))
    })
}

pub fn run_actions(actions: &str) -> Result<(), Error> {
    run_actions_at(actions, None)
}

/// The prepared form of one definition's action text, kept on the definition that owns the text
/// (plans/archive/Profiling3.md W1): filled at its first run, after which a run takes no lock, hashes no XML and is not
/// bound by the shared cache's cap. Clones share it. It belongs to the text its owner was made with; an owner whose
/// text changes makes a new one.
#[derive(Clone, Default)]
pub struct PreparedActions(std::sync::Arc<OnceLock<Prepared>>);

impl std::fmt::Debug for PreparedActions {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(if self.0.get().is_some() {
            "PreparedActions(ready)"
        } else {
            "PreparedActions"
        })
    }
}

impl PreparedActions {
    /// Run `actions`, the text this cell belongs to, named after `source` in errors and stack traces.
    pub fn run(&self, actions: &str, source: Option<&moqui_lib::error::SourceLocation>) -> Result<(), Error> {
        self.run_with(|| std::borrow::Cow::Borrowed(actions), source)
    }

    /// [`Self::run`] of a text made only when the cell is still empty (a rule's actions wrapped in `<actions>`).
    pub fn run_with<'a>(
        &self,
        actions: impl FnOnce() -> std::borrow::Cow<'a, str>,
        source: Option<&moqui_lib::error::SourceLocation>,
    ) -> Result<(), Error> {
        // a Try's trace runs the traced script, and leaves this cell to the script the text always has
        if super::trace::active() {
            return run_traced(&actions(), source);
        }
        let prepared = match self.0.get() {
            Some(prepared) => prepared,
            None => {
                let actions = actions();
                if actions.as_bytes().contains(&0) {
                    return Err(Error::new("script source contains a null byte"));
                }
                let mut prepared = generated(&actions)?;
                if let Some(file_name) = file_name_of(source) {
                    prepared.script = prepared.script.with_file_name(&file_name);
                }
                // another thread may have filled it first: the same text gives the same script
                let _ = self.0.set(prepared);
                self.0.get().expect("the cell was just set")
            }
        };
        let _profile = crate::telemetry::profile::span("phase", "actions");
        run_prepared(prepared)
    }
}

impl PreparedActions {
    /// [`Self::run`], and what a `return` of the text's scripts gave: null when none did. Not for a text a trace or a
    /// preview of proposed text may run.
    pub fn run_value(&self, actions: &str) -> Result<moqui_lib::object::Value, Error> {
        if actions.as_bytes().contains(&0) {
            return Err(Error::new("script source contains a null byte"));
        }
        let script = match self.0.get() {
            Some(prepared) => prepared.script.clone(),
            None => {
                let prepared = generated(actions)?;
                self.0.get_or_init(|| prepared).script.clone()
            }
        };
        let _profile = crate::telemetry::profile::span("phase", "actions");
        let _unchecked = super::runtime::WidgetWrap::set(false);
        super::runtime::eval_script_text_value(&script)
            .map_err(|err| with_source_line(err, script.text(), script.file_name()))
    }
}

fn file_name_of(source: Option<&moqui_lib::error::SourceLocation>) -> Option<String> {
    source.and_then(|source| {
        source
            .file
            .as_ref()
            .map(|file| format!("{file}#actions-{}-{}.generated.js", source.line, source.column))
    })
}

/// Run a prepared text: its plan when it has one that applies, else its script.
fn run_prepared(prepared: &Prepared) -> Result<(), Error> {
    if let Some(done) = prepared.plan.as_deref().and_then(set::SetPlan::run) {
        return done;
    }
    // Data preparation may do what a browser cannot, so a widget check in progress stands down while the actions run.
    let _unchecked = super::runtime::WidgetWrap::set(false);
    let script = &prepared.script;
    super::runtime::eval_script_text(script).map_err(|err| with_source_line(err, script.text(), script.file_name()))
}

/// Name generated JavaScript after its owning actions, without pretending generated lines are XML lines.
pub(crate) fn run_actions_at(actions: &str, source: Option<&moqui_lib::error::SourceLocation>) -> Result<(), Error> {
    if actions.as_bytes().contains(&0) {
        return Err(Error::new("script source contains a null byte"));
    }
    let _profile = crate::telemetry::profile::span("phase", "actions");
    if super::trace::active() {
        if crate::script::preview::skipped() {
            return Ok(());
        }
        let _preview = crate::script::preview::enter_entry()?;
        return run_traced(actions, source);
    }
    let mut prepared = generated(actions)?;
    if let Some(file_name) = file_name_of(source) {
        prepared.script = prepared.script.with_file_name(&file_name);
    }
    // an actions snippet of a definition (a drop-down's entity-options, a form-list's count find) runs on the preview's
    // allow-list host while a preview holds the runtime; a service's or a rule's own runs under its frame, on the whole
    // host (SEC-AI-102); skipped in a preview asked for inside a running script
    if crate::script::preview::skipped() {
        return Ok(());
    }
    let _preview = crate::script::preview::enter_entry()?;
    run_prepared(&prepared)
}

/// A traced run of `actions` (`super::trace`): its script generated with the trace calls, kept apart from the scripts
/// of normal runs, and no set plan, so every element is counted.
fn run_traced(actions: &str, source: Option<&moqui_lib::error::SourceLocation>) -> Result<(), Error> {
    if actions.as_bytes().contains(&0) {
        return Err(Error::new("script source contains a null byte"));
    }
    let mut script = traced_script(actions)?;
    if let Some(file_name) = file_name_of(source) {
        script = script.with_file_name(&file_name);
    }
    let block = super::trace::Block::enter(source, actions);
    let _unchecked = super::runtime::WidgetWrap::set(false);
    let result = super::runtime::eval_script_text(&script)
        .map_err(|err| with_source_line(err, script.text(), script.file_name()));
    block.finish(&result);
    result
}

/// The traced scripts, by action text: few texts are traced, for a while.
fn traced_scripts() -> &'static Mutex<super::bounded::BoundedMap<String, ScriptText>> {
    static SCRIPTS: OnceLock<Mutex<super::bounded::BoundedMap<String, ScriptText>>> = OnceLock::new();
    SCRIPTS.get_or_init(|| Mutex::new(super::bounded::BoundedMap::with_bytes(256, 8 * 1024 * 1024)))
}

fn traced_script(xml: &str) -> Result<ScriptText, Error> {
    if let Some(script) = lock(traced_scripts()).get(xml) {
        return Ok(script);
    }
    let script = ScriptText::new(generated_source_with(xml, false, true)?);
    let bytes = xml.len() + script.text().len();
    lock(traced_scripts()).insert_sized(xml.to_string(), script.clone(), bytes);
    Ok(script)
}

/// Evaluate a `<condition>` element as `<if>` does. Its children are xml-actions conditions
/// (`expression`, `compare`, `and`, `or`, `not`), and all of them must hold. An element with no
/// condition macro is an error, never a pass.
pub fn eval_condition_element(xml: &str) -> Result<bool, Error> {
    if xml.as_bytes().contains(&0) {
        return Err(Error::new("script source contains a null byte"));
    }
    let root = MNode::parse_text("condition", xml)?;
    if !root.has_name("condition") {
        return Err(Error::new(format!(
            "expected a condition element, found {}",
            root.name()
        )));
    }
    // The children of an `and` render joined by `&&`, or `true` when there are none.
    let mut combined = String::from("<and>");
    for child in root.child_iter() {
        combined.push_str(&child.write_string());
    }
    combined.push_str("</and>");
    let script = generated(&combined)?.script;
    // Only the root `actions` macro strips the raw-region marks of multi-line user code.
    super::runtime::eval_condition(&script.text().replace(['\u{1}', '\u{2}'], ""))
}

/// The JavaScript expression a `<condition>` element (`xml`) is, as [`eval_condition_element`] evaluates it: a rule's
/// condition written into a spec as `ec.resource.condition(...)` (the Dev AIDE's Save as spec of a gitECA rule).
///
/// # Errors
///
/// As [`eval_condition_element`], without running anything.
pub fn condition_source(xml: &str) -> Result<String, Error> {
    if xml.as_bytes().contains(&0) {
        return Err(Error::new("script source contains a null byte"));
    }
    let root = MNode::parse_text("condition", xml)?;
    if !root.has_name("condition") {
        return Err(Error::new(format!(
            "expected a condition element, found {}",
            root.name()
        )));
    }
    let mut combined = String::from("<and>");
    for child in root.child_iter() {
        combined.push_str(&child.write_string());
    }
    combined.push_str("</and>");
    let source = generated_source_with(&combined, false, false)?;
    Ok(source.replace(['\u{1}', '\u{2}'], "").trim().to_string())
}

/// [`eval_condition_element`] for a condition group made once: `<and>` holding the condition macros.
pub fn eval_condition_group(and_xml: &str) -> Result<bool, Error> {
    if and_xml.as_bytes().contains(&0) {
        return Err(Error::new("script source contains a null byte"));
    }
    let script = generated(and_xml)?.script;
    super::runtime::eval_condition(&script.text().replace(['\u{1}', '\u{2}'], ""))
}

/// An error at `eval_script:LINE:COL` with that line of the generated script after it, so a failure in actions points at
/// the statement. With `MOQUI_ACTIONS_DEBUG` set, the element comment above it is shown too.
fn with_source_line(err: Error, source: &str, file_name: &str) -> Error {
    let message = err.message();
    let line = message
        .split_once(&format!("{file_name}:"))
        .and_then(|(_, after)| after.split(':').next()?.parse::<usize>().ok());
    let Some(line) = line.filter(|line| *line > 0) else {
        return err;
    };
    let lines: Vec<&str> = source.lines().collect();
    let Some(text) = lines.get(line - 1) else {
        return err;
    };
    let mut detail = format!("\n    at generated line {line}: {}", text.trim());
    if let Some(comment) = lines[..line - 1]
        .iter()
        .rev()
        .map(|text| text.trim())
        .find(|text| text.starts_with("//"))
    {
        detail.push_str(&format!("\n    after {comment}"));
    }
    let message = format!("{}{detail}", message.trim_end());
    err.with_message(message)
}

/// Generate the script for `xml` and parse it, without running anything. Definition load calls
/// this, so an expression that is not JavaScript fails the service there.
///
/// # Errors
///
/// Returns an error when the XML does not generate, or the generated script does not parse.
pub fn check_actions(xml: &str) -> Result<(), Error> {
    if xml.trim().is_empty() {
        return Ok(());
    }
    let script = generated(xml)?.script;
    super::parse::check_program(script.text())
}

/// The JavaScript the framework runs for an `<actions>` XML text, as the service writer's Generated view shows it
/// (plans/archive/design-dev-aide.md 9.2): with `debug`, each statement after a comment naming its element, as
/// `MOQUI_ACTIONS_DEBUG` writes it. Not cached, and not the cache's.
///
/// # Errors
///
/// Returns an error when the XML does not parse or does not generate.
pub fn generated_source(xml: &str, debug: bool) -> Result<String, Error> {
    generated_source_with(xml, debug, false)
}

/// [`generated_source`], and with `trace` the script a traced run runs (`super::trace`): each statement element between
/// a `__moquiTrace` call that counts it and one that reads the names it set, by its path under the `actions` element.
/// Without `trace` it is the script a run runs.
///
/// # Errors
///
/// As [`generated_source`].
pub fn generated_source_with(xml: &str, debug: bool, trace: bool) -> Result<String, Error> {
    if super::run::in_script() {
        generate_apart_on(xml, debug, trace)
    } else {
        generate_on(xml, debug, trace)
    }
}

/// The script generated for `xml`, as text (cached as [`check_actions`] leaves it).
pub(crate) fn generated_text(xml: &str) -> Result<String, Error> {
    Ok(generated(xml)?.script.text().to_string())
}

fn generated(xml: &str) -> Result<Prepared, Error> {
    let scripts = generated_scripts();
    let cached = lock(scripts).get(xml);
    if let Some(prepared) = cached {
        return Ok(prepared);
    }
    // Not under the lock: two threads may generate the same text, and the second insert is the same script.
    let script = ScriptText::new(generate(xml)?);
    let bytes = xml.len() + script.text().len();
    // the script is generated first, so a text that does not generate is the same error with a plan or without
    let prepared = Prepared {
        script,
        plan: set::SetPlan::of(xml).map(std::sync::Arc::new),
    };
    lock(scripts).insert_sized(xml.to_string(), prepared.clone(), bytes);
    Ok(prepared)
}

fn generate(xml: &str) -> Result<String, Error> {
    let debug = std::env::var_os(DEBUG_ENV);
    let source = if super::run::in_script() {
        generate_apart_on(xml, debug.is_some(), false)?
    } else {
        generate_on(xml, debug.is_some(), false)?
    };
    if debug.is_some_and(|value| value == "dump") {
        eprintln!("---- generated action script ----");
        for (index, line) in source.lines().enumerate() {
            eprintln!("{:>4}: {line}", index + 1);
        }
    }
    Ok(source)
}

fn generate_on(xml: &str, debug: bool, trace: bool) -> Result<String, Error> {
    let root = MNode::parse_text("actions", xml)?;
    reject(&root)?;
    let (support, actions) = macro_modules()?;
    super::oxide::walker::generate_actions(&root, support, actions, debug, trace)
}

/// The script of `xml` as a run runs it, untraced.
#[cfg(test)]
fn generate_with(xml: &str, debug: bool) -> Result<String, Error> {
    generate_on(xml, debug, false)
}

/// [`generate_with`] on the generator thread.
#[cfg(test)]
fn generate_apart(xml: &str, debug: bool) -> Result<String, Error> {
    generate_apart_on(xml, debug, false)
}

/// The stack of the thread that generates for a running script, as much as the outermost script on a worker has.
const GENERATOR_STACK: usize = 2 * 1024 * 1024;

/// A generation for the generator thread: the text and `debug`, as the caller would generate it.
struct Job {
    xml: String,
    debug: bool,
    trace: bool,
    /// The caller's script deadline, which bounds the generation as it would on the caller's thread.
    deadline: Option<Instant>,
    reply: mpsc::Sender<Result<String, Error>>,
}

/// Generate on a thread of its own. Text first generated inside a script, as the actions of a screen whose definition
/// loads while a template renders a link to it, would otherwise get only what is left of that script's stack, and the
/// macros recurse over the XML. Generation is a function of the text alone, so where it runs does not matter.
fn generate_apart_on(xml: &str, debug: bool, trace: bool) -> Result<String, Error> {
    static GENERATOR: OnceLock<Mutex<mpsc::Sender<Job>>> = OnceLock::new();
    let sender = GENERATOR.get_or_init(|| {
        let (sender, jobs) = mpsc::channel::<Job>();
        let started = std::thread::Builder::new()
            .name("xml-actions-generator".into())
            .stack_size(GENERATOR_STACK)
            .spawn(move || {
                for job in jobs {
                    let _deadline = job
                        .deadline
                        .map(|at| DeadlineGuard::new(Some(at.saturating_duration_since(Instant::now()))));
                    let generated = generate_on(&job.xml, job.debug, job.trace);
                    let _ = job.reply.send(generated);
                }
            });
        if let Err(err) = started {
            tracing::warn!("could not start the XML actions generator thread: {err}");
        }
        Mutex::new(sender)
    });
    let (reply, result) = mpsc::channel();
    let job = Job {
        xml: xml.to_string(),
        debug,
        trace,
        deadline: DEADLINE.with(std::cell::Cell::get),
        reply,
    };
    let sent = lock(sender).send(job);
    match sent {
        Ok(()) => result
            .recv()
            .unwrap_or_else(|_| Err(Error::new("the XML actions generator thread stopped"))),
        Err(_) => generate_on(xml, debug, trace),
    }
}

fn reject(node: &MNode) -> Result<(), Error> {
    if node.has_name("entity-data") {
        return Err(Error::new("entity-data is not implemented"));
    }
    if node.has_name("service-call") && node.attribute_is("async", "distribute") {
        return Err(Error::new("async=\"distribute\" is not a host method"));
    }
    // An async call has no results to give: its out-map was dropped and the next line read null (Big-Reviews1 4.5).
    if node.has_name("service-call")
        && node.has_attribute("async")
        && !node.attribute_is("async", "false")
        && node.attribute("out-map").is_some_and(|text| !text.is_empty())
    {
        return Err(Error::new(format!(
            "service-call {}: an async call has no out-map, it gives no results",
            node.attribute("name").unwrap_or_default()
        )));
    }
    if node.has_name("service-call") {
        reject_optional(node)?;
    }
    for child in node.child_iter() {
        reject(&child)?;
    }
    Ok(())
}

/// An optional call (`optional="true"`, Big-Reviews1 4.6) runs in a transaction of its own and takes back its errors, so
/// it goes with no `ignore-error`, no async run, no multi call and no transaction but a new one; `failure-field` is its
/// alone.
fn reject_optional(node: &MNode) -> Result<(), Error> {
    let name = node.attribute("name").unwrap_or_default();
    let refused = |why: &str| Err(Error::new(format!("service-call {name}: {why}")));
    if !node.attribute_is("optional", "true") {
        if node.attribute("failure-field").is_some_and(|text| !text.is_empty()) {
            return refused("failure-field is for an optional call (optional=\"true\")");
        }
        return Ok(());
    }
    if node.attribute_is("ignore-error", "true") {
        return refused("an optional call takes back its own errors, so it has no ignore-error");
    }
    if node.has_attribute("async") && !node.attribute_is("async", "false") {
        return refused("an optional call gives its results or its failure, so it is not async");
    }
    // a multi call's rows run in the caller's transaction, which a failing row marks for rollback
    if node
        .attribute("multi")
        .is_some_and(|multi| !multi.is_empty() && multi != "false")
    {
        return refused("an optional call runs in a transaction of its own, so it is not a multi call");
    }
    if let Some(tx) = node.attribute("transaction").filter(|text| !text.is_empty()) {
        if tx != "force-new" && tx != "force-cache" {
            return refused(
                "an optional call runs in a transaction of its own: transaction is force-new or force-cache",
            );
        }
    }
    Ok(())
}

#[path = "actions_set.rs"]
mod set;

pub(crate) use set::{is_empty_value, is_groovy_false};

#[cfg(test)]
#[path = "actions_tests.rs"]
mod tests;
