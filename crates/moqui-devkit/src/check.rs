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

//! The checks of a Moqui XML file (plans/archive/design-dev-aide.md 5.6, F8): the schema digest (an unknown element or
//! attribute, a missing required attribute, a value outside its enumeration), the reference rules (an unknown entity,
//! field, service, service parameter or location), and the expression lint (a JavaScript expression or script that
//! does not parse). Each problem names its rule and the section of the coding-agent skill that has it, so the Problems
//! panel, `moqui check` and an agent read the same words.
//!
//! The text may be an editor's unsaved buffer: everything but a service file's expression lint reads the text given.
//!
//! Schema problems are warnings: the XSDs trail some attributes and values the framework reads (a `condition` on a
//! `conditional-response`, `template="fancy"`), so they inform without failing `moqui check`. A reference that does
//! not resolve, an expression that does not parse and XML that does not parse are errors.

use std::path::Path;
use std::sync::Arc;

use moqui_lib::node::MNode;

use crate::refs::{self, RefKind};
use crate::schema::{self, Digest, ElementSpec};
use crate::{Problem, Severity};
use moqui_core::context::{ExecutionContext, ExecutionContextFactory};
use moqui_core::script::untrusted;

/// The skill whose sections hold the rules the checks quote.
pub const SKILL_FILE: &str = "framework/skill/moqui-coding-agent.md";

/// The rule of an expression, script or file too long to check, or whose check could not run: a warning, with no
/// sentence of its own (the detail says why).
pub const UNCHECKED_RULE: &str = "expression.unchecked";

/// Each rule, the skill section that explains it, and the sentence of that section the problems quote.
pub const RULES: &[(&str, &str, &str)] = &[
    (
        "xml.parse",
        "Checks",
        "A file that does not parse as XML keeps the definitions loaded before.",
    ),
    (
        "vue.template",
        "Checks",
        "A .qvue template that Vue's compiler refuses does not render.",
    ),
    (
        "schema.unknown-element",
        "Checks",
        "An element the schema does not allow here is a typo or misplaced.",
    ),
    (
        "schema.unknown-attribute",
        "Checks",
        "An attribute the schema does not define for the element is ignored.",
    ),
    ("schema.missing-attribute", "Checks", "A required attribute is missing."),
    ("schema.value", "Checks", "The value is not one the attribute allows."),
    (
        "schema.static-expression",
        "Checks",
        "The attribute takes one of its listed values as written, so a ${} in it is not expanded.",
    ),
    (
        "reference.entity",
        "References",
        "No entity or view entity has this name.",
    ),
    (
        "reference.service",
        "References",
        "No service has this name, and it is not an entity-auto name of an entity.",
    ),
    (
        "reference.field",
        "References",
        "The entity of the find around it has no field of this name.",
    ),
    (
        "reference.parameter",
        "References",
        "The service called has no in-parameter of this name.",
    ),
    ("reference.location", "References", "Nothing is at this location."),
    (
        "reference.required",
        "References",
        "A required in-parameter of a service the form's transition calls is given by no field, field-map or parameter.",
    ),
    (
        "expression",
        "Expressions",
        "Expressions and scripts are JavaScript, and this one does not parse.",
    ),
    (
        "service.definition",
        "Checks",
        "The service does not register as written.",
    ),
    (
        "extension.base",
        "Extending",
        "A screen-extend file names no base screen at its path.",
    ),
    (
        "extension.anchor",
        "Extending",
        "The base screen has no element of this name to extend.",
    ),
    ("extension.entity", "Extending", "No entity has this name to extend."),
    (
        "extension.rule",
        "Extending",
        "No service or entity has this name for the rule to run on.",
    ),
    (
        crate::agent_tool_check::DEFINITION,
        "Agent tools",
        "A tool that does not read as written is left out of its screen.",
    ),
    (
        crate::agent_tool_check::INCLUDE,
        "Agent tools",
        "An include names a tool of the screen at its location.",
    ),
    (
        crate::agent_tool_check::DOCUMENT,
        "Agent tools",
        "A `document` is a parameter of a tool that changes that one document, and neither deletes nor sends.",
    ),
    (
        crate::agent_tool_check::BUDGET,
        "Agent tools",
        "A screen has at most 8 tools, which take at most 4,000 characters with its skill text.",
    ),
];

fn problem(path: &str, line: u32, column: u32, severity: Severity, rule: &str, detail: &str) -> Problem {
    let (section, sentence) = RULES
        .iter()
        .find(|(name, _, _)| *name == rule)
        .map_or(("Checks", ""), |(_, section, sentence)| (*section, *sentence));
    let message = if sentence.is_empty() {
        detail.to_string()
    } else {
        format!("{detail}: {sentence}")
    };
    Problem {
        path: path.to_string(),
        line,
        column,
        severity,
        rule: rule.to_string(),
        message,
        skill: Some(format!("{SKILL_FILE}#{section}")),
    }
}

/// The problems of `text`, the content of the file at `path` (saved or not), on `factory`'s model, in the entered
/// context or a new one.
#[must_use]
pub fn check_text(factory: &Arc<ExecutionContextFactory>, path: &Path, text: &str) -> Vec<Problem> {
    let entered_here = ExecutionContext::with_current(|_| ())
        .is_none()
        .then(|| factory.new_context());
    let _entered = entered_here.as_ref().map(ExecutionContext::enter);
    let _authz = entered_here.as_ref().map(ExecutionContext::disable_authz);
    let display = path.display().to_string();
    // a .qvue is a Vue file, its template compiled by Vue as the client does: no XML (`&&` in an attribute is Vue's own)
    if path.extension().is_some_and(|ext| ext == "qvue") {
        return check_qvue(factory, &display, text);
    }
    let root = match MNode::parse_text(&display, text) {
        Ok(root) => root,
        Err(err) => {
            let message = err.to_string();
            let (line, column) = parse_error_position(&message);
            // the place is the problem's own line and column: the file's path in the text only crowds an editor's line
            let place = format!(" ({display}:{line}:{column})");
            let detail = if line > 0 { message.replace(&place, "") } else { message };
            return vec![problem(&display, line, column, Severity::Error, "xml.parse", &detail)];
        }
    };
    let mut problems = Vec::new();
    let lines = LineIndex::new(text);
    let digest = Some(root.name())
        .filter(|name| schema::root_applies(name, in_component(path).as_deref()))
        .and_then(|name| schema::digest(&xsd_dir(factory), &name));
    if let Some(digest) = digest {
        check_schema(&digest, &root, None, &display, &lines, &mut problems);
    }
    check_references(factory, &root, &display, &lines, &mut problems);
    if matches!(root.name().as_str(), "screen" | "screen-extend") {
        let base = extended_screen(factory, path).filter(|_| root.has_name("screen-extend"));
        for found in crate::agent_tool_check::problems(factory, &root, base.as_deref()) {
            problems.push(problem(
                &display,
                found.node.line(),
                found.node.column(),
                if found.maybe {
                    Severity::Warning
                } else {
                    Severity::Error
                },
                found.rule,
                &found.detail,
            ));
        }
    }
    check_expressions(factory, path, text, &root, &display, &mut problems);
    problems.sort_by_key(|problem| (problem.line, problem.column));
    problems.dedup();
    problems
}

/// The location of the screen a `screen-extend` file at `path` extends.
fn extended_screen(factory: &ExecutionContextFactory, path: &Path) -> Option<String> {
    factory.components().iter().find_map(|component| {
        let rest = path.strip_prefix(&component.location).ok()?;
        let location = format!(
            "component://{}/{}",
            component.name,
            rest.to_string_lossy().replace('\\', "/")
        );
        Some(crate::index::extract::extended_location(&location)).filter(|base| !base.is_empty())
    })
}

/// The schema problems of `root`, a parsed Moqui XML file or a merged conf, against the XSDs in `xsd_dir`: those
/// [`check_text`] reports, as warnings, with no factory. `text`, when it is the file `root` was parsed from, places each
/// attribute's problem on its own line; empty places it on its element's. None for a root no XSD defines, or a HEMP root
/// outside a component's `hemp/` ([`schema::root_applies`]).
#[must_use]
pub fn schema_problems(xsd_dir: &Path, root: &MNode, path: &str, text: &str) -> Vec<Problem> {
    let mut problems = Vec::new();
    if !schema::root_applies(&root.name(), in_component(Path::new(path)).as_deref()) {
        return problems;
    }
    if let Some(digest) = schema::digest(xsd_dir, &root.name()) {
        check_schema(&digest, root, None, path, &LineIndex::new(text), &mut problems);
    }
    problems
}

/// `path` relative to the directory of the component it is in, the nearest directory above it with a `component.xml`
/// (a loaded component, or one in a worktree no server loads); `None` when it is in none.
fn in_component(path: &Path) -> Option<String> {
    let mut dir = path.parent();
    while let Some(at) = dir.filter(|at| !at.as_os_str().is_empty()) {
        if at.join("component.xml").is_file() {
            let relative = path.strip_prefix(at).ok()?;
            return Some(relative.to_string_lossy().replace('\\', "/"));
        }
        dir = at.parent();
    }
    None
}

/// The framework's XSDs: the factory's framework directory, else the one this build knows (a test factory's framework
/// directory may hold none).
#[must_use]
pub fn xsd_dir(factory: &ExecutionContextFactory) -> std::path::PathBuf {
    let dir = factory.framework_dir().join("xsd");
    if moqui_lib::vfs::is_file(dir.join("mr-xml-screen.xsd")) {
        dir
    } else {
        moqui_core::context::framework_dir().join("xsd")
    }
}

/// The problems of a `.qvue` file's template, compiled by Vue's compiler of the webroot component's libraries; a warning when
/// that is not built or does not run.
fn check_qvue(factory: &Arc<ExecutionContextFactory>, display: &str, text: &str) -> Vec<Problem> {
    let compiler = factory
        .components()
        .iter()
        .find(|component| component.name == "webroot")
        .map(|webroot| webroot.location.join("screen/webroot/libs/vue/compiler-dom.cjs.js"))
        .or_else(|| {
            // the webroot beside the framework, where no component list was read
            let base = moqui_core::context::framework_dir().join("..");
            Some(base.join("webroot/screen/webroot/libs/vue/compiler-dom.cjs.js"))
        })
        .and_then(|path| std::fs::read_to_string(path).ok());
    let Some(compiler) = compiler else {
        let why = "its template is not checked: Vue's compiler is not built (./moq build-js)";
        return vec![problem(display, 0, 0, Severity::Warning, UNCHECKED_RULE, why)];
    };
    match moqui_core::screen::vue_check::qvue_template_errors(&compiler, text) {
        Ok(errors) => errors
            .into_iter()
            .map(|(line, column, message)| problem(display, line, column, Severity::Error, "vue.template", &message))
            .collect(),
        Err(err) => {
            let why = format!("its template was not compiled: {err}");
            vec![problem(display, 0, 0, Severity::Warning, UNCHECKED_RULE, &why)]
        }
    }
}

/// The problems of the file at `path` as it is on disk.
#[must_use]
pub fn check_file(factory: &Arc<ExecutionContextFactory>, path: &Path) -> Vec<Problem> {
    match std::fs::read_to_string(path) {
        Ok(text) => check_text(factory, path, &text),
        Err(err) => vec![Problem::file_error(
            &path.display().to_string(),
            "file.read",
            err.to_string(),
        )],
    }
}

fn check_schema(
    digest: &Digest,
    node: &MNode,
    parent: Option<&ElementSpec>,
    path: &str,
    lines: &LineIndex<'_>,
    problems: &mut Vec<Problem>,
) {
    let name = node.name();
    let spec = digest.element(&name);
    let Some(spec) = spec else {
        if parent.is_some_and(|parent| !parent.open_children) {
            problems.push(problem(
                path,
                node.line(),
                node.column(),
                Severity::Warning,
                "schema.unknown-element",
                &format!(
                    "<{name}> is not allowed in <{}>",
                    parent.map_or("", |parent| parent.name.as_str())
                ),
            ));
        }
        return;
    };
    if let Some(parent) = parent {
        if !parent.open_children && !parent.children.contains(&name) {
            problems.push(problem(
                path,
                node.line(),
                node.column(),
                Severity::Warning,
                "schema.unknown-element",
                &format!("<{name}> is not allowed in <{}>", parent.name),
            ));
        }
    }
    node.for_each_attribute(|attribute, value| {
        if attribute.starts_with("xmlns") || attribute.starts_with("xsi:") {
            return;
        }
        let (line, column) = lines.attribute(node.line(), node.column(), attribute);
        match spec.attribute(attribute) {
            None if !spec.open_attributes => problems.push(problem(
                path,
                line,
                column,
                Severity::Warning,
                "schema.unknown-attribute",
                &format!("<{name}> has no attribute {attribute}"),
            )),
            // An expression where the schema lists the values (a plain enumeration or boolean, not an `-expandable`
            // type): the renderers read it as written (Big-Reviews1 4.5, Framework B1-1).
            Some(declared) if !declared.values.is_empty() && !declared.open_values && value.contains("${") => {
                problems.push(problem(
                    path,
                    line,
                    column,
                    Severity::Warning,
                    "schema.static-expression",
                    &format!(
                        "{attribute}=\"{value}\" on <{name}> is not expanded; allowed: {}",
                        declared.values.join(", ")
                    ),
                ));
            }
            Some(declared)
                if !declared.values.is_empty()
                    && !declared.open_values
                    && refs::is_literal(value)
                    && !declared.values.iter().any(|allowed| allowed == value) =>
            {
                problems.push(problem(
                    path,
                    line,
                    column,
                    Severity::Warning,
                    "schema.value",
                    &format!(
                        "{attribute}=\"{value}\" on <{name}>; allowed: {}",
                        declared.values.join(", ")
                    ),
                ));
            }
            _ => {}
        }
    });
    for declared in spec.attributes.iter().filter(|declared| declared.required) {
        if !node.has_attribute(&declared.name) {
            problems.push(problem(
                path,
                node.line(),
                node.column(),
                Severity::Warning,
                "schema.missing-attribute",
                &format!("<{name}> needs {}", declared.name),
            ));
        }
    }
    for child in node.child_iter() {
        check_schema(digest, &child, Some(spec), path, lines, problems);
    }
}

fn check_references(
    factory: &ExecutionContextFactory,
    root: &MNode,
    path: &str,
    lines: &LineIndex<'_>,
    problems: &mut Vec<Problem>,
) {
    let facade = factory.entity();
    let mut stack = vec![root.clone()];
    while let Some(node) = stack.pop() {
        stack.extend(node.child_iter());
        let element = node.name();
        node.for_each_attribute(|attribute, value| {
            let Some(rule) = refs::rule_for(&element, attribute) else {
                return;
            };
            if !refs::is_literal(value) {
                return;
            }
            let found = match rule.kind {
                RefKind::Entity => facade.as_ref().map_or(Ok(()), |facade| {
                    if moqui_core::entity::info::is_entity_defined(facade, value) {
                        Ok(())
                    } else {
                        Err(("reference.entity", format!("entity {value}")))
                    }
                }),
                RefKind::Service => {
                    if moqui_core::service::is_service_defined(value, facade.as_ref()) {
                        Ok(())
                    } else {
                        Err(("reference.service", format!("service {value}")))
                    }
                }
                RefKind::FindField => match (refs::find_entity_of(&node), facade.as_ref()) {
                    (Some(entity), Some(facade)) if refs::is_literal(&entity) => {
                        // `order-by` and `select-field` take a comma list, each name with an optional `-`, `+` or `^`.
                        let missing: Vec<&str> = refs::field_names(value)
                            .filter(|field| {
                                facade.with_model(|model| {
                                    model
                                        .entity(&entity)
                                        .is_ok_and(|def| !def.can_read(field).unwrap_or(false))
                                })
                            })
                            .collect();
                        if missing.is_empty() {
                            Ok(())
                        } else {
                            Err(("reference.field", format!("field {} of {entity}", missing.join(", "))))
                        }
                    }
                    _ => Ok(()),
                },
                RefKind::ServiceParameter => match refs::service_of(&node).filter(|name| refs::is_literal(name)) {
                    Some(service) => match moqui_core::service::define::find(&service) {
                        Some(def)
                            if def.implements.is_empty()
                                && !def.in_params.is_empty()
                                && !def.in_params.iter().any(|param| param.name == value) =>
                        {
                            Err(("reference.parameter", format!("in-parameter {value} of {service}")))
                        }
                        _ => Ok(()),
                    },
                    None => Ok(()),
                },
                RefKind::Location => {
                    if !value.contains("://") || value.starts_with("http") {
                        Ok(())
                    } else {
                        let location = value.split('#').next().unwrap_or(value);
                        match factory.resource().get(location) {
                            Ok(resource) if resource.exists() => Ok(()),
                            _ => Err(("reference.location", format!("location {value}"))),
                        }
                    }
                }
            };
            if let Err((rule, detail)) = found {
                let (line, column) = lines.attribute(node.line(), node.column(), attribute);
                problems.push(problem(path, line, column, Severity::Error, rule, &detail));
            }
        });
    }
}

/// The expressions of a screen, form or services file: each attribute, script body and actions block parsed. The text
/// is untrusted (a file being saved, a model's proposal), and a parse of text nested deep would overflow the stack it
/// runs on: the screen lint reads each unit through `untrusted` (on a stack sized to it, up to its cap), and the service
/// check runs in one `untrusted::run` sized to the largest unit of the file. A file past `MAX_FILE`, or a unit past
/// its cap, is a warning that it was not checked.
fn check_expressions(
    factory: &Arc<ExecutionContextFactory>,
    path: &Path,
    text: &str,
    root: &MNode,
    display: &str,
    problems: &mut Vec<Problem>,
) {
    let services = root.has_name("services");
    if !services && !crate::screen_lint::lints_root(&root.name()) {
        return;
    }
    let unchecked = |why: String| {
        problem(
            display,
            0,
            0,
            Severity::Warning,
            UNCHECKED_RULE,
            &format!("The expressions were {why}"),
        )
    };
    // a screen's actions blocks cost more to generate than a service's, and no screen this long is written by hand
    let cap = if services {
        untrusted::MAX_FILE
    } else {
        untrusted::MAX_SCREEN_FILE
    };
    if text.len() > cap {
        let too_large: untrusted::Bounded<()> = untrusted::Bounded::TooLarge { len: text.len(), cap };
        problems.extend(too_large.unchecked().map(unchecked));
        return;
    }
    // Screens, forms and widget templates: the screen lint reads the text, each unit through `untrusted`.
    if let Ok(Some(report)) = crate::screen_lint::lint_screen_text(path, text) {
        lint_problems(&report, display, problems);
        return;
    }
    if !services {
        return;
    }
    // A service file: each unit the loader parses, as given (a proposal is not on disk yet), through `untrusted`: an
    // error, a depth the loader cannot take, or a warning that it was not checked.
    service_unit_problems(root, display, problems);
    // The service check, which reads the file on disk, when the text is what is on disk. Its parses are
    // the service loader's, inline: they run on a check's thread sized to the largest unit of what was read and
    // compared (a write between that read and the check's own is the writer's file, as any file on disk is).
    let Ok(disk) = std::fs::read_to_string(path) else {
        return;
    };
    if disk != text {
        return;
    }
    let largest = largest_unit(root);
    let checked = untrusted::run(largest, untrusted::MAX_CHECKED, || {
        let entered_here = ExecutionContext::with_current(|_| ())
            .is_none()
            .then(|| factory.new_context());
        let _entered = entered_here.as_ref().map(ExecutionContext::enter);
        let _authz = entered_here.as_ref().map(ExecutionContext::disable_authz);
        moqui_core::service::check(&[path.to_path_buf()])
    });
    if let Some(why) = checked.unchecked() {
        problems.push(unchecked(why));
        return;
    }
    if let Some(Ok(failures)) = checked.done() {
        for failure in failures {
            let rule = if failure.contains("parse") || failure.contains("JavaScript") || failure.contains("expression")
            {
                "expression"
            } else {
                "service.definition"
            };
            problems.push(problem(display, 0, 0, Severity::Error, rule, &failure));
        }
    }
}

/// The problems of each unit of a services file the service loader parses: each `actions` block (the script it
/// generates), each `script` body and expression attribute outside one, checked through `untrusted` as the loader would
/// parse them, within the file's time ([`untrusted::FILE_BUDGET`]).
fn service_unit_problems(root: &MNode, display: &str, problems: &mut Vec<Problem>) {
    let until = std::time::Instant::now() + untrusted::FILE_BUDGET;
    let mut nodes = vec![root.clone()];
    while let Some(node) = nodes.pop() {
        if std::time::Instant::now() >= until {
            problems.push(problem(
                display,
                node.line(),
                0,
                Severity::Warning,
                UNCHECKED_RULE,
                &format!(
                    "{} and what follows were not checked: over the {} s a file's checks may take",
                    node.name(),
                    untrusted::FILE_BUDGET.as_secs()
                ),
            ));
            return;
        }
        let mut found = |checked: untrusted::Bounded<Option<String>>, what: String| match checked {
            untrusted::Bounded::Done(None) => {}
            untrusted::Bounded::Done(Some(error)) => problems.push(problem(
                display,
                node.line(),
                0,
                Severity::Error,
                "expression",
                &format!("{what}: {error}"),
            )),
            other => problems.push(problem(
                display,
                node.line(),
                0,
                Severity::Warning,
                UNCHECKED_RULE,
                &format!("{what}: {}", other.unchecked().unwrap_or_default()),
            )),
        };
        if node.has_name("actions") {
            // its scripts, attributes and their depth are in the script it generates
            let checked = match untrusted::check_actions(&node.write_string()) {
                untrusted::Bounded::Done(result) => untrusted::Bounded::Done(result.err().map(|err| err.to_string())),
                untrusted::Bounded::TooLarge { len, cap } => untrusted::Bounded::TooLarge { len, cap },
                untrusted::Bounded::NotRun(why) => untrusted::Bounded::NotRun(why),
            };
            found(checked, "actions".to_string());
            continue;
        }
        if node.has_name("script") {
            if let Some(body) = node.text() {
                let checked = untrusted::js_error(&body, untrusted::MAX_CHECKED);
                found(map_error(checked), "script".to_string());
            }
        }
        for (key, value) in node.attributes() {
            if matches!(key.as_str(), "from" | "condition" | "default" | "in-map") {
                // the loader parses an attribute of any length: read up to a body's cap, not an attribute's
                let checked = untrusted::js_error(&value, untrusted::MAX_CHECKED);
                found(map_error(checked), format!("{}@{key}", node.name()));
            }
        }
        nodes.extend(node.child_iter());
    }
}

/// A check's error as its text.
fn map_error(checked: untrusted::Bounded<Option<moqui_core::context::Error>>) -> untrusted::Bounded<Option<String>> {
    match checked {
        untrusted::Bounded::Done(error) => untrusted::Bounded::Done(error.map(|err| err.to_string())),
        untrusted::Bounded::TooLarge { len, cap } => untrusted::Bounded::TooLarge { len, cap },
        untrusted::Bounded::NotRun(why) => untrusted::Bounded::NotRun(why),
    }
}

/// The length of the largest unit of a file the service loader parses on its own: an `actions` block (the script it
/// generates), an attribute (an expression), or an element's text (a script body). Walked without recursion.
fn largest_unit(root: &MNode) -> usize {
    let mut largest = 0;
    let mut nodes = vec![root.clone()];
    while let Some(node) = nodes.pop() {
        if node.has_name("actions") {
            largest = largest.max(node.write_string().len());
        }
        for (_, value) in node.attributes() {
            largest = largest.max(value.len());
        }
        largest = largest.max(node.text().map_or(0, |text| text.len()));
        nodes.extend(node.child_iter());
    }
    largest
}

/// The problems of the screen lint's report of a file.
fn lint_problems(report: &crate::screen_lint::FileReport, display: &str, problems: &mut Vec<Problem>) {
    for site in &report.sites {
        if let Some(why) = &site.unchecked {
            problems.push(problem(
                display,
                site.line,
                0,
                Severity::Warning,
                UNCHECKED_RULE,
                &format!("{}@{}: {why}", site.element, site.attribute),
            ));
        }
        if let Some(error) = &site.error {
            problems.push(problem(
                display,
                site.line,
                0,
                Severity::Error,
                "expression",
                &format!("{}@{}: {error}", site.element, site.attribute),
            ));
        }
    }
    for (line, error) in report.generated_errors.iter().chain(&report.template_errors) {
        problems.push(problem(display, *line, 0, Severity::Error, "expression", error));
    }
    for (line, why) in &report.unchecked {
        problems.push(problem(display, *line, 0, Severity::Warning, UNCHECKED_RULE, why));
    }
}

/// The problems of each file at `paths` as it is on disk ([`check_file`]), read on one check's thread sized for the
/// largest unit a check reads: each file's checks run there, inline, and share its parser and the actions generator's
/// engine, as `moqui check` reads many files. When that thread is busy or does not start, each file is checked alone.
#[must_use]
pub fn check_files(factory: &Arc<ExecutionContextFactory>, paths: &[std::path::PathBuf]) -> Vec<Problem> {
    let all = || {
        paths
            .iter()
            .flat_map(|path| check_file(factory, path))
            .collect::<Vec<_>>()
    };
    match untrusted::run(untrusted::MAX_CHECKED, untrusted::MAX_CHECKED, all) {
        untrusted::Bounded::Done(found) => found,
        _ => all(),
    }
}

/// The extensions of every component (plans/archive/design-dev-aide.md 5.6), from the artifact index read into memory: each
/// `screen-extend` file has a base screen at its path and each form, section or container it names there (a transition
/// replaces the base screen's of its name or adds one),
/// each `extend-entity` an entity, and each ECA rule the service or entity it runs on.
#[must_use]
pub fn check_extensions(factory: &Arc<ExecutionContextFactory>) -> Vec<Problem> {
    let index = crate::index::MemoryIndex::build(factory);
    let extensions = index.extensions(&[]);
    let mut problems = extension_problems(&extensions);
    problems.extend(required_problems(&index));
    problems.extend(agent_budget_problems(factory, &extensions));
    problems
}

/// The extended screens whose tools for agents are past their budget with every extension merged, a problem of each
/// extension: a file alone is checked by [`check_text`].
fn agent_budget_problems(
    factory: &Arc<ExecutionContextFactory>,
    extensions: &[crate::index::Extension],
) -> Vec<Problem> {
    let screens = moqui_core::screen::ScreenFacade::of(factory);
    extensions
        .iter()
        .filter(|extension| extension.kind == "screen-extend" && extension.ref_type == "extend" && extension.resolved)
        .filter_map(|extension| {
            let location = extension.target.strip_prefix("screen:").unwrap_or(&extension.target);
            let screen = screens.screen_def(factory, location).ok()?;
            let why = crate::agent_tool_check::screen_over_budget(&screen)?;
            let detail = format!("{location}: {why}");
            Some(problem(
                &extension.path,
                extension.line,
                0,
                Severity::Error,
                crate::agent_tool_check::BUDGET,
                &detail,
            ))
        })
        .collect()
}

/// The forms whose transition calls a service with a required in-parameter that has no default and that nothing the
/// form posts gives: no field of the form (its own, its `auto-fields`, the form it extends), no `field-map` of the call,
/// no `parameter` of the transition or its screen, none of its `hidden-parameters`, and not the ids of the rows
/// selected when it is a form of a `row-selection` (its `parameter`, else its `id-field`). A warning on the form: an
/// `in-map` expression or a parameter of the URL may give it at run time. A form whose transition has a call with an
/// `in-map` of its own, which the index cannot read, one with `pass-through-parameters`, and a service the index
/// knows no parameters of, are not checked.
#[must_use]
pub fn required_problems(index: &crate::index::MemoryIndex) -> Vec<Problem> {
    use std::collections::{HashMap, HashSet};
    // the parameters each transition and screen declares (not the ones a transition's service-call gives it), and the
    // parameters each form's bindings reach
    let mut parameters: HashMap<&str, HashSet<&str>> = HashMap::new();
    for artifact in index
        .artifacts
        .iter()
        .filter(|artifact| artifact.kind == "parameter" && artifact.origin.is_empty())
    {
        if let (Some(parent), Some((_, _, name))) = (
            artifact.parent.as_deref(),
            crate::index::extract::parse_parameter_id(&artifact.id),
        ) {
            if parent.starts_with("transition:") || parent.starts_with("screen:") {
                parameters.entry(parent).or_default().insert(name);
            }
        }
    }
    let mut bound: HashMap<&str, HashSet<&str>> = HashMap::new();
    for (_, binding) in &index.bindings {
        bound
            .entry(binding.from.as_str())
            .or_default()
            .insert(binding.to_id.as_str());
    }
    let mut problems = Vec::new();
    for form in index
        .artifacts
        .iter()
        .filter(|artifact| artifact.kind == "form" && artifact.origin.is_empty())
    {
        let calls = index.resolver.form_calls(&form.id);
        if calls.is_empty() || calls.iter().any(|call| !call.passes) {
            continue;
        }
        // a form that passes on its URL's parameters may give any of them
        let (form_given, pass_through) = index.resolver.form_given(&form.id);
        if pass_through {
            continue;
        }
        let screen_of = |id: &str| -> String {
            id.split_once(':')
                .and_then(|(_, rest)| rest.rsplit_once('#'))
                .map(|(screen, _)| format!("screen:{screen}"))
                .unwrap_or_default()
        };
        let mut given: HashSet<&str> = form_given.iter().map(String::as_str).collect();
        for owner in [
            calls[0].transition.clone(),
            screen_of(&calls[0].transition),
            screen_of(&form.id),
        ] {
            given.extend(parameters.get(owner.as_str()).into_iter().flatten().copied());
        }
        let posted = bound.get(form.id.as_str());
        for call in &calls {
            let Some(params) = index.resolver.in_parameters(&call.service) else {
                continue;
            };
            let missing: Vec<&str> = params
                .iter()
                .filter(|(_, required, default)| *required && !*default)
                .map(|(name, _, _)| name.as_str())
                .filter(|name| !given.contains(name))
                .filter(|name| !call.maps.iter().any(|(_, to)| to == name))
                .filter(|name| {
                    !posted.is_some_and(|ids| {
                        ids.iter().any(|id| {
                            crate::index::extract::parse_parameter_id(id)
                                .is_some_and(|(of, _, to)| to == *name && of.starts_with("service:"))
                        })
                    })
                })
                .collect();
            if missing.is_empty() {
                continue;
            }
            problems.push(problem(
                &form.path,
                form.line,
                form.column,
                Severity::Warning,
                "reference.required",
                &format!(
                    "form {} posts to {}, whose service {} has required in-parameter {} (an in-map expression or a URL \
                     parameter may give it at run time)",
                    form.name,
                    call.transition,
                    call.service,
                    missing.join(", ")
                ),
            ));
        }
    }
    problems
}

/// The problems of the extensions whose targets are gone.
#[must_use]
pub fn extension_problems(extensions: &[crate::index::Extension]) -> Vec<Problem> {
    extensions
        .iter()
        .filter(|extension| !extension.resolved)
        .map(|extension| {
            let (rule, detail) = match (extension.ref_type.as_str(), extension.kind.as_str()) {
                ("anchor", _) => (
                    "extension.anchor",
                    format!("\"{}\" extends {}", extension.target, extension.scope),
                ),
                (_, "screen-extend") => ("extension.base", format!("no screen at {}", extension.target)),
                (_, "extend-entity") => ("extension.entity", format!("extend-entity {}", extension.target)),
                (_, kind) => ("extension.rule", format!("{kind} on {}", extension.target)),
            };
            problem(&extension.path, extension.line, 0, Severity::Error, rule, &detail)
        })
        .collect()
}

/// Line and column of a parse error message that names them (`line 3, column 7`, or `:3:7`), else 0.
fn parse_error_position(message: &str) -> (u32, u32) {
    let number_after = |key: &str| -> Option<u32> {
        let (_, rest) = message.split_once(key)?;
        rest.trim_start()
            .chars()
            .take_while(char::is_ascii_digit)
            .collect::<String>()
            .parse()
            .ok()
    };
    if let Some(line) = number_after("line") {
        return (line, number_after("column").unwrap_or(0));
    }
    // "… (path:line:column)", as MNode::parse_text names the place
    message
        .rsplit_once('(')
        .and_then(|(_, place)| {
            let mut parts = place.trim_end().trim_end_matches(')').rsplitn(3, ':');
            let column = parts.next()?.parse().ok()?;
            let line = parts.next()?.parse().ok()?;
            Some((line, column))
        })
        .unwrap_or((0, 0))
}

/// The lines of the text, to place a problem on the attribute it is about.
struct LineIndex<'a> {
    lines: Vec<&'a str>,
}

impl<'a> LineIndex<'a> {
    fn new(text: &'a str) -> Self {
        Self {
            lines: text.split('\n').collect(),
        }
    }

    /// The 1-based line and column of `attribute=` in the start tag that begins at `line` and `column`, else the start
    /// tag's own position.
    fn attribute(&self, line: u32, column: u32, attribute: &str) -> (u32, u32) {
        let start_line = line.max(1) as usize - 1;
        let pattern = format!("{attribute}=");
        for (offset, text) in self.lines.iter().enumerate().skip(start_line).take(40) {
            let from = if offset == start_line {
                text.char_indices()
                    .nth(column.saturating_sub(1) as usize)
                    .map_or(0, |(at, _)| at)
            } else {
                0
            };
            let mut search = from;
            while let Some(found) = text[search..].find(&pattern) {
                let at = search + found;
                let before = text[..at].chars().last();
                if before.is_none_or(|ch| ch.is_whitespace()) {
                    let column = text[..at].chars().count() + 1;
                    return (
                        u32::try_from(offset + 1).unwrap_or(line),
                        u32::try_from(column).unwrap_or(column as u32),
                    );
                }
                search = at + pattern.len();
            }
            if text[from..].contains('>') && offset > start_line {
                break;
            }
        }
        (line, column)
    }
}

/// What `moqui check --agreement` (F19, plans/archive/design-dev-aide.md 21.7) says of a commit about to be made, from the group
/// server's answer (`/rest/s1/moqui/hosting/agreement`: `known`, `required`, `signed`, `signUrl`) and the files staged
/// for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AgreementVerdict {
    /// Signed, or the repository has no agreement on.
    Fine,
    /// The server does not decide it here (no agreement check); the message says where to ask.
    Unknown(String),
    /// The author has not signed and the commit is the signature itself (only `AUTHORS.md`): it goes ahead.
    Signing,
    /// The author has not signed: a warning, which fails the hook, with where to sign.
    Unsigned(String),
}

/// The verdict of `answer` for `email` and the `staged` paths.
#[must_use]
pub fn agreement_verdict(answer: &serde_json::Value, email: &str, staged: &[String]) -> AgreementVerdict {
    let flag = |key: &str| answer[key].as_bool() == Some(true);
    if !flag("known") {
        let by = answer["application"].as_str().filter(|name| !name.is_empty());
        return AgreementVerdict::Unknown(match by {
            Some(application) => format!("the server does not decide the agreement here: {application} keeps it"),
            None => "the server decides no contributor agreement for this repository".to_string(),
        });
    }
    if !flag("required") || flag("signed") {
        return AgreementVerdict::Fine;
    }
    if !staged.is_empty()
        && staged
            .iter()
            .all(|path| path == "AUTHORS.md" || path.ends_with("/AUTHORS.md"))
    {
        return AgreementVerdict::Signing;
    }
    let sign = answer["signUrl"]
        .as_str()
        .filter(|url| !url.is_empty())
        .map(|url| format!(": sign at {url}"))
        .unwrap_or_else(|| ": add your line under both lists of AUTHORS.md and commit it alone".to_string());
    AgreementVerdict::Unsigned(format!(
        "{} has not signed this repository's contributor agreement{sign}",
        if email.is_empty() { "the commit's author" } else { email }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unsigned_author_is_warned_unless_the_commit_is_the_signature() {
        let unsigned =
            serde_json::json!({ "known": true, "required": true, "signed": false, "signUrl": "https://h/x" });
        let staged = vec!["service/a.xml".to_string()];
        assert!(matches!(agreement_verdict(&unsigned, "a@example.com", &staged),
            AgreementVerdict::Unsigned(text) if text.contains("a@example.com") && text.contains("https://h/x")));
        assert_eq!(
            agreement_verdict(&unsigned, "a@example.com", &["AUTHORS.md".to_string()]),
            AgreementVerdict::Signing
        );
        let signed = serde_json::json!({ "known": true, "required": true, "signed": true });
        assert_eq!(agreement_verdict(&signed, "", &staged), AgreementVerdict::Fine);
        let off = serde_json::json!({ "known": true, "required": false });
        assert_eq!(agreement_verdict(&off, "", &staged), AgreementVerdict::Fine);
        let kept = serde_json::json!({ "known": false, "application": "smithy" });
        assert!(
            matches!(agreement_verdict(&kept, "", &staged), AgreementVerdict::Unknown(text) if text.contains("smithy"))
        );
    }

    #[test]
    fn a_parse_error_position_is_the_numbers_after_line_and_column() {
        assert_eq!(parse_error_position("bad tag at line 3, column 7"), (3, 7));
        assert_eq!(parse_error_position("unexpected end at line 12"), (12, 0));
        assert_eq!(parse_error_position("no position"), (0, 0));
        assert_eq!(parse_error_position("é line é"), (0, 0));
    }

    #[test]
    fn an_attribute_is_found_in_its_start_tag() {
        let text = "<a>\n  <entity-find entity-name=\"X\"\n      list=\"y\"/>\n</a>";
        let lines = LineIndex::new(text);
        assert_eq!(lines.attribute(2, 3, "entity-name"), (2, 16));
        assert_eq!(lines.attribute(2, 3, "list"), (3, 7));
        assert_eq!(lines.attribute(2, 3, "none"), (2, 3));
    }

    /// A screen's script body and a services file's script nested deep are checked through `check_text` from a worker's
    /// 2 MiB stack without overflowing it: each is a problem, not the end of the process. A file past MAX_FILE, or an
    /// expression attribute past MAX_ATTRIBUTE, is a warning that it was not checked.
    #[test]
    fn deep_untrusted_text_is_checked_without_overflow() {
        let ctx = ExecutionContextFactory::test_context_with_components(
            "",
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
            Vec::new(),
        );
        ctx.factory().set_entity(moqui_core::testing::open());
        let factory = ctx.factory().clone();
        // deep enough to overflow a 2 MiB stack many times over, in a release build as in a debug one
        let deep = "[".repeat(20_000);
        let screen = format!("<screen>\n<actions><script>{deep}</script></actions>\n</screen>\n");
        let services = format!(
            "<services>\n<service verb=\"run\" noun=\"Deep\"><actions><script>{deep}</script></actions></service>\n</services>\n"
        );
        let dir = std::env::temp_dir().join(format!("moqui-deep-check-{}", std::process::id()));
        let service_file = dir.join("service/deep/DeepServices.xml");
        std::fs::create_dir_all(service_file.parent().unwrap()).unwrap();
        std::fs::write(&service_file, &services).unwrap();
        let huge = format!(
            "<screen>\n<widgets><label text=\"{}\"/></widgets>\n</screen>\n",
            "x".repeat(untrusted::MAX_FILE)
        );
        // an expression attribute past MAX_ATTRIBUTE in a file of any size: that unit is not parsed, and said
        let long = format!(
            "<screen>\n<actions><set field=\"a\" from=\"{}1\"/></actions>\n</screen>\n",
            "1+".repeat(untrusted::MAX_ATTRIBUTE)
        );
        let checked = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                let rules = |path: &Path, text: &str| -> Vec<(String, Severity)> {
                    check_text(&factory, path, text)
                        .into_iter()
                        .map(|problem| (problem.rule, problem.severity))
                        .collect()
                };
                (
                    rules(Path::new("/tmp/screen/Deep.xml"), &screen),
                    rules(&service_file, &services),
                    rules(Path::new("/tmp/screen/Huge.xml"), &huge),
                    rules(Path::new("/tmp/screen/Long.xml"), &long),
                )
            })
            .unwrap()
            .join()
            .expect("checked in a 2 MiB stack");
        let _ = std::fs::remove_dir_all(&dir);
        let expression = |found: &[(String, Severity)], severity: Severity| {
            found.iter().any(|(rule, at)| rule == "expression" && *at == severity)
        };
        assert!(expression(&checked.0, Severity::Error), "the screen: {:?}", checked.0);
        assert!(
            expression(&checked.1, Severity::Error),
            "the services file: {:?}",
            checked.1
        );
        assert!(
            checked
                .2
                .iter()
                .any(|(rule, at)| rule == UNCHECKED_RULE && *at == Severity::Warning),
            "the huge screen: {:?}",
            checked.2
        );
        assert!(
            checked
                .3
                .iter()
                .any(|(rule, at)| rule == UNCHECKED_RULE && *at == Severity::Warning),
            "the long expression: {:?}",
            checked.3
        );
    }

    /// A services file larger than MAX_CHECKED whose units are small still has its service check: the check runs on a
    /// stack sized to its largest unit, and finds the one service with a broken expression.
    #[test]
    fn a_large_services_file_of_small_units_is_checked() {
        let ctx = ExecutionContextFactory::test_context_with_components(
            "",
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
            Vec::new(),
        );
        ctx.factory().set_entity(moqui_core::testing::open());
        let _entered = ctx.enter();
        let services: String = (0..3_000)
            .map(|at| format!("<service verb=\"run\" noun=\"Small{at}\"><actions><set field=\"a\" value=\"{at}\"/></actions></service>\n"))
            .collect();
        let text = format!(
            "<services>\n{services}<service verb=\"run\" noun=\"Broken\"><actions><set field=\"a\" from=\"1 +\"/></actions></service>\n</services>\n"
        );
        assert!(text.len() > untrusted::MAX_CHECKED, "{}", text.len());
        let dir = std::env::temp_dir().join(format!("moqui-large-services-{}", std::process::id()));
        let file = dir.join("service/large/LargeServices.xml");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, &text).unwrap();
        let problems = check_text(ctx.factory(), &file, &text);
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            problems
                .iter()
                .any(|problem| problem.severity == Severity::Error && problem.message.contains("Broken")),
            "{problems:?}"
        );
        assert!(
            !problems.iter().any(|problem| problem.rule == UNCHECKED_RULE),
            "{problems:?}"
        );
    }

    /// A services file whose script nests deeper than the loader can parse is an error through check_text, whether or
    /// not it is on disk (a proposal is not): the loader would overflow its stack on it once it is saved.
    #[test]
    fn a_services_file_nested_too_deep_is_an_error() {
        let ctx = ExecutionContextFactory::test_context_with_components(
            "",
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
            Vec::new(),
        );
        ctx.factory().set_entity(moqui_core::testing::open());
        let factory = ctx.factory().clone();
        let script = format!("const x={}1{}", "[".repeat(120_000), "]".repeat(120_000));
        let text = format!(
            "<services>\n<service verb=\"run\" noun=\"Deep\"><actions><script>{script}</script></actions></service>\n</services>\n"
        );
        let problems = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(move || check_text(&factory, Path::new("/tmp/service/deep/DeepServices.xml"), &text))
            .unwrap()
            .join()
            .expect("checked in a 2 MiB stack");
        assert!(
            problems
                .iter()
                .any(|problem| problem.severity == Severity::Error && problem.message.contains("nested")),
            "{problems:?}"
        );
    }

    /// A `${}` in an attribute whose type only lists values is read as written by the renderers: a warning. One whose type
    /// is `-expandable` (a link's `btn-type`, a box's `type`, a section-iterate's `paginate`) is expanded, and is not; a
    /// link's `link-type` chooses the markup when the template is made, so it takes no expression
    /// (Big-Reviews1 4.5, Framework B1-1).
    #[test]
    fn an_expression_where_the_schema_lists_the_values_is_a_warning() {
        let ctx = ExecutionContextFactory::test_context_with_components(
            "",
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
            Vec::new(),
        );
        ctx.factory().set_entity(moqui_core::testing::open());
        let _entered = ctx.enter();
        let text = r#"<screen require-authentication="false">
    <widgets>
        <link url="." text="Go" btn-type="${tone}"/>
        <link url="." text="Go" link-type="${kind}"/>
        <container-box type="${tone}"><box-body><label text="x"/></box-body></container-box>
        <section-iterate name="Rows" list="rows" entry="row" paginate="${pages}"><widgets><label text="y"/></widgets></section-iterate>
    </widgets>
</screen>"#;
        let found: Vec<(String, u32)> = check_text(ctx.factory(), Path::new("/tmp/screen/Expressions.xml"), text)
            .into_iter()
            .filter(|problem| problem.rule.starts_with("schema."))
            .map(|problem| (problem.rule, problem.line))
            .collect();
        assert_eq!(found, vec![("schema.static-expression".to_string(), 4)], "{found:?}");
    }

    /// A .qvue is no XML: its template is compiled by Vue, so `&&` and `<` in an attribute are fine, and a template Vue
    /// refuses is an error at its line; the desktop shell's Root.qvue checks clean.
    #[test]
    fn a_qvue_template_is_compiled_by_vue_not_read_as_xml() {
        let ctx = ExecutionContextFactory::test_context_with_components(
            "",
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
            Vec::new(),
        );
        let _entered = ctx.enter();
        let good = "<template>\n  <div v-show=\"a && !b\" :x=\"1 < 2\">ok</div>\n</template>\n<script>\nmodule.exports = {}\n</script>\n";
        assert_eq!(check_text(ctx.factory(), Path::new("/tmp/A.qvue"), good), Vec::new());
        let broken = "<template>\n  <div>\n    <span>open\n  </div>\n</template>\n";
        let found = check_text(ctx.factory(), Path::new("/tmp/B.qvue"), broken);
        assert!(
            !found.is_empty() && found.iter().all(|problem| problem.rule == "vue.template"),
            "{found:?}"
        );
        assert!(found.iter().any(|problem| (2..=4).contains(&problem.line)), "{found:?}");
        let root =
            moqui_core::context::framework_dir().join("../../../../crates/moqui-desktop/shell/screens/Root.qvue");
        assert_eq!(check_file(ctx.factory(), &root), Vec::new(), "{}", root.display());
    }

    #[test]
    fn a_service_file_with_each_kind_of_problem() {
        let ctx = ExecutionContextFactory::test_context_with_components(
            "",
            moqui_core::service::ServicePools::idle(),
            moqui_core::context::framework_dir(),
            Vec::new(),
        );
        let facade = moqui_core::testing::open();
        ctx.factory().set_entity(facade);
        let _entered = ctx.enter();
        let text = r#"<services>
    <service verb="run" noun="Thing" bogus="1">
        <actions>
            <entity-find entity-name="moqui.basic.Enumeration" list="enums" cache="sometimes">
                <econdition field-name="noSuchField" value="X"/></entity-find>
            <entity-find-one entity-name="no.such.Entity" value-field="x"/>
            <service-call name="no.such.Service.run#Thing"/>
            <script location="component://no-such-component/script/x.js"/>
        </actions>
        <no-such-element/>
        <actions><entity-find entity-name="moqui.test.TestCustom" list="tests">
            <econdition field-name="customFields.weight:number-decimal" from="weight"/>
            <econdition field-name="customFields.no-key" value="X"/><order-by field-name="-customFields.severity"/>
        </entity-find></actions>
    </service>
</services>"#;
        let problems = check_text(ctx.factory(), Path::new("/tmp/service/test/Things.xml"), text);
        let rules: Vec<(&str, u32)> = problems
            .iter()
            .map(|problem| (problem.rule.as_str(), problem.line))
            .collect();
        for expected in [
            ("schema.unknown-attribute", 2),
            ("schema.value", 4),
            ("reference.field", 5),
            ("reference.entity", 6),
            ("reference.service", 7),
            ("reference.location", 8),
            ("schema.unknown-element", 10),
        ] {
            assert!(rules.contains(&expected), "{expected:?} not in {rules:?}");
        }
        // a key of a json field is a name a find takes, one that is not a key is not
        let on_custom = problems.iter().filter(|problem| (12..15).contains(&problem.line));
        let on_custom: Vec<(&str, u32)> = on_custom.map(|problem| (problem.rule.as_str(), problem.line)).collect();
        assert_eq!(on_custom, [("reference.field", 13)]);
        let field = problems
            .iter()
            .find(|problem| problem.rule == "reference.field")
            .unwrap();
        assert_eq!(field.column, 29, "{field:?}");
        assert_eq!(
            field.skill.as_deref(),
            Some("framework/skill/moqui-coding-agent.md#References")
        );
        assert!(field.message.contains("noSuchField"), "{}", field.message);
        let broken = check_text(ctx.factory(), Path::new("/tmp/x.xml"), "<services>\n  <service>");
        assert_eq!(broken[0].rule, "xml.parse");
        let mismatched = check_text(
            ctx.factory(),
            Path::new("/tmp/x.xml"),
            "<services>\n<service/>\n</servicesx>",
        );
        assert_eq!(
            (mismatched[0].line, mismatched[0].column > 0),
            (3, true),
            "{:?}",
            mismatched[0]
        );
        assert!(
            !mismatched[0].message.contains("/tmp/x.xml"),
            "{}",
            mismatched[0].message
        );
    }

    #[test]
    fn every_rule_quotes_a_sentence_of_its_skill_section() {
        let skill = moqui_core::context::framework_dir().join("skill/moqui-coding-agent.md");
        let text = std::fs::read_to_string(&skill).unwrap();
        for (rule, section, sentence) in RULES {
            let heading = format!("## {section}");
            let start = text
                .find(&heading)
                .unwrap_or_else(|| panic!("{rule}: no section {heading}"));
            let end = text[start + heading.len()..]
                .find("\n## ")
                .map_or(text.len(), |at| start + heading.len() + at);
            assert!(
                text[start..end].contains(sentence),
                "{rule}: section {section} does not say {sentence:?}"
            );
        }
    }
}
