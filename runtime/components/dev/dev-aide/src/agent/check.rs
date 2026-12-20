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

//! `check` (plans/archive/design-dev-aide.md 13.2, READ): the checks of a file, saved or as proposed text (the schema, the
//! references, the expressions; D17's upstream edit), each problem naming its rule and the skill section that has it;
//! with no file, the problems of the last reloads. The words are the editor's Problems panel's, so a person and a model
//! fix them the same way.

use moqui_core::script::untrusted;
use moqui_devkit::{check, recent_reports, Problem, Severity};
use moqui_llm::run::context::TurnContext;
use moqui_llm::tools::format::ToolError;
use moqui_llm::tools::schema::{object, Property};
use moqui_llm::tools::{caps, title, AgentTool, Classification, ToolOutcome, ToolSpec};
use serde_json::{json, Value as Json};

use super::{arg, file, not_read, session_context};
use crate::tier::Tier;
use crate::workspace::Context;

/// The rule of an edit to an upstream component while the lock is on, and its skill section.
pub(crate) const UPSTREAM_RULE: &str = "upstream.edit";
pub(crate) const UPSTREAM_SKILL: &str = "dev-aide/skill/site-customizing.md#Extend, do not fork";

pub struct CheckTool(ToolSpec);

impl Default for CheckTool {
    fn default() -> Self {
        let mut spec = ToolSpec::new(
            "check",
            "Check a Moqui file, saved or as proposed text: schema, references, expressions, and whether an edit there is \
             an upstream edit that belongs in the site component. Each problem names its rule and the skill section with \
             it. With no file: the problems of the last reloads. With project, a file of another Moqui project, checked \
             on that project's model.",
            object(&[
                Property::optional("file", "string", "component://<component>/<path>, or root:path"),
                Property::optional("text", "string", "The proposed text of the file; the saved text when left out"),
                Property::optional("project", "string", super::artifact::PROJECT_ARG),
                Property::optional("projectLayout", "string", super::artifact::PROJECT_LAYOUT_ARG),
            ]),
            Classification::Read,
        )
        .needs(&[caps::DEV]);
        spec.mcp = true;
        Self(spec)
    }
}

impl AgentTool for CheckTool {
    fn spec(&self) -> &ToolSpec {
        &self.0
    }

    fn title(&self, args: &Json) -> Option<String> {
        let mut title = match arg(args, "file") {
            Some(file) => title::path(file),
            None => "the last reloads".to_string(),
        };
        if args.get("text").is_some_and(Json::is_string) {
            title.push_str(" as proposed");
        }
        if let Some(project) = arg(args, "project") {
            title.push_str(&format!(" in {}", title::file_name(project)));
        }
        Some(title)
    }

    fn call(&self, ctx: &mut TurnContext<'_>, args: Json) -> ToolOutcome {
        match run(ctx, &args) {
            Ok(answer) => super::json(&answer).with_brief(brief_of(&answer)),
            Err(error) => error.outcome(),
        }
    }
}

/// What a check found: its errors, else its problems.
fn brief_of(answer: &Json) -> Option<String> {
    let errors = answer["errors"]
        .as_u64()
        .and_then(|errors| usize::try_from(errors).ok());
    let problems = answer["problems"].as_array()?.len();
    Some(match errors {
        Some(errors) if errors > 0 => title::counted(errors, "error"),
        _ if problems > 0 => title::counted(problems, "problem"),
        _ => "no problems".to_string(),
    })
}

fn run(ctx: &TurnContext<'_>, args: &Json) -> Result<Json, ToolError> {
    let context = session_context(ctx, Tier::View)?;
    if let Some(project) = super::artifact::project_of(&context, args, true)? {
        return check_in_project(&project, args);
    }
    let Some(named) = arg(args, "file") else {
        let reports = recent_reports(&context.factory);
        let problems: Vec<&Problem> = reports.iter().take(20).flat_map(|report| report.problems()).collect();
        return Ok(json!({"lastReloads": reports.len().min(20), "problems": problems}));
    };
    let named = file(&context, named)?;
    let proposed = args.get("text").and_then(Json::as_str);
    let text = match proposed {
        Some(text) => text.to_string(),
        None => std::fs::read_to_string(&named.path).map_err(|err| not_read(&context, &named, &err))?,
    };
    let mut problems = problems_of(&context, &named.path, &text);
    if proposed.is_some() {
        problems.extend(upstream_problem(&context, named.root, &named.relative, &named.path));
    }
    let errors = problems
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .count();
    Ok(json!({"file": named.shown, "errors": errors, "problems": problems}))
}

/// The checks of a file of another project (`project`), saved or as proposed text, on that project's model. With no
/// file: the files of the project that did not read.
fn check_in_project(project: &moqui_devkit::project::cache::ProjectIndex, args: &Json) -> Result<Json, ToolError> {
    let named = super::artifact::project_json(project);
    let Some(file) = arg(args, "file") else {
        let summary = project.summary();
        return Ok(
            json!({"project": named, "files": summary.files, "artifacts": summary.artifacts,
            "notRead": summary.problems.iter().map(|(path, why)| json!({"file": path, "message": why})).collect::<Vec<_>>()}),
        );
    };
    let path = super::artifact::project_file(project, file)?;
    let shown = project.location_of(&path).unwrap_or_else(|| path.display().to_string());
    let text = match args.get("text").and_then(Json::as_str) {
        Some(text) => text.to_string(),
        None => std::fs::read_to_string(&path).map_err(|err| ToolError::new("not_read", format!("{shown}: {err}")))?,
    };
    let problems = project.check(&path, &text);
    let errors = problems
        .iter()
        .filter(|problem| problem.severity == Severity::Error)
        .count();
    Ok(json!({"project": named, "file": shown, "errors": errors, "problems": problems}))
}

/// The checks of `text` as the file at `path`: an XML file's schema, references and expressions; a JavaScript file's
/// syntax (a script, a spec).
pub(crate) fn problems_of(context: &Context, path: &std::path::Path, text: &str) -> Vec<Problem> {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("xml") => check::check_text(&context.factory, path, text),
        Some("js") => js_problems(path, text),
        _ => Vec::new(),
    }
}

/// The rule of a JavaScript file that does not parse, and the skill section of a spec's form.
pub(crate) const JS_RULE: &str = "js.syntax";
const SPEC_SKILL: &str = "dev-aide/skill/moqui-specs.md#Specs";

/// A JavaScript file's first syntax error, at its line and column. A spec is read as the test harness reads it, each
/// condition line of a `then` or `expect` a statement of its own (`end_condition_lines`, which adds no line), so a line
/// that starts with a regex or a bracket is not joined to the one before, and parsed as the harness parses it (a
/// script, no top-level `return`). The text is untrusted: a file past `MAX_CHECKED`, or one whose check could not
/// run, is a warning that it was not checked.
fn js_problems(path: &std::path::Path, text: &str) -> Vec<Problem> {
    let spec = path.to_str().is_some_and(|name| name.ends_with(".spec.js"));
    let unchecked = |why: String| Problem {
        path: path.display().to_string(),
        line: 0,
        column: 0,
        severity: Severity::Warning,
        rule: JS_RULE.to_string(),
        message: format!("The syntax was {why}"),
        skill: None,
    };
    if text.len() > untrusted::MAX_CHECKED {
        let too_large: untrusted::Bounded<()> = untrusted::Bounded::TooLarge {
            len: text.len(),
            cap: untrusted::MAX_CHECKED,
        };
        return too_large.unchecked().map(unchecked).into_iter().collect();
    }
    let (parsed, kind) = if spec {
        (
            moqui_devkit::testkit::end_condition_lines(text),
            untrusted::JsFile::Spec,
        )
    } else {
        (std::borrow::Cow::Borrowed(text), untrusted::JsFile::Script)
    };
    let checked = untrusted::syntax_error(&parsed, kind);
    if let Some(why) = checked.unchecked() {
        return vec![unchecked(why)];
    }
    let Some((offset, message)) = checked.done().flatten() else {
        return Vec::new();
    };
    let before = parsed.get(..offset.min(parsed.len())).unwrap_or(&parsed);
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().map_or(0, |last| last.chars().count()) + 1;
    vec![Problem {
        path: path.display().to_string(),
        line: u32::try_from(line).unwrap_or(u32::MAX),
        column: u32::try_from(column).unwrap_or(u32::MAX),
        severity: Severity::Error,
        rule: JS_RULE.to_string(),
        message: format!("The text is not JavaScript: {message}"),
        skill: spec.then(|| SPEC_SKILL.to_string()),
    }]
}

/// D17's rule: a change to a file of an upstream component while the lock is on, with where the extension goes. A site
/// component's file and any file of a root Settings marks as developed here are the instance's own work: no problem.
pub(crate) fn upstream_problem(
    context: &Context,
    root: &crate::roots::Root,
    relative: &str,
    path: &std::path::Path,
) -> Option<Problem> {
    if root.is_own_path(relative) || context.upstream_edits() {
        return None;
    }
    let component = root
        .component_of(relative)
        .map_or_else(|| root.label.clone(), |component| component.name.clone());
    let site = super::loaded_site(context).unwrap_or_else(|| "a site component".to_string());
    let extension = match relative.split('/').find(|part| !part.is_empty() && *part != component) {
        Some("entity") => "an extend-entity in the site component's entity file",
        Some("screen") => "a screen-extend file in the site component's screen-extend directory",
        Some("service") => "a new service, or a SECA rule, in the site component",
        Some("data") => "a seed data file in the site component",
        _ => "an extension in the site component",
    };
    Some(Problem {
        path: path.display().to_string(),
        line: 0,
        column: 0,
        severity: Severity::Error,
        rule: UPSTREAM_RULE.to_string(),
        message: format!(
            "{component} is upstream: extend it in {site} with {extension}. An edit to an upstream component is a fork \
             that every upgrade fights."
        ),
        skill: Some(UPSTREAM_SKILL.to_string()),
    })
}
moqui_llm::submit_tool!(CheckTool);

#[cfg(test)]
mod tests {
    use super::*;

    /// A spec that does not parse is a problem at its place, with the specs skill; one that parses has none.
    #[test]
    fn a_spec_that_does_not_parse_is_a_problem_at_its_place() {
        let path = std::path::Path::new("/w/example/test/CreateExample.spec.js");
        let good = "spec({ setupSpec() { login(\"john.doe\") } })\nfeature(\"a\", { expect() {\n    const errors = \
                    checkData(`<entity-facade-xml/>`)\n    errors.length == 0\n} })\n";
        assert!(js_problems(path, good).is_empty());
        // a condition line that starts with a regex is a statement of its own, as the harness runs it
        let regex_line = "feature(\"a\", {\n    expect() {\n        const text = \"ab\"\n        /a/.test(text)\n        [1].length == 1\n    },\n})\n";
        assert!(
            untrusted::syntax_error(regex_line, untrusted::JsFile::Spec)
                .done()
                .flatten()
                .is_some(),
            "joined raw, the lines do not parse"
        );
        // as the harness parses a spec: a top-level return is an error there, which a script may have
        let returned = js_problems(path, "spec({})\nreturn 1\n");
        assert_eq!(
            returned.first().map(|problem| (problem.line, problem.severity)),
            Some((2, Severity::Error))
        );
        assert!(js_problems(
            std::path::Path::new("/w/example/service/Run.js"),
            "spec({})\nreturn 1\n"
        )
        .is_empty());
        // too large to check is said, as a warning
        let huge = js_problems(path, &" ".repeat(untrusted::MAX_CHECKED + 1));
        assert_eq!(
            huge.first().map(|problem| problem.severity),
            Some(Severity::Warning),
            "{huge:?}"
        );
        assert!(
            js_problems(path, regex_line).is_empty(),
            "{:?}",
            js_problems(path, regex_line)
        );
        let bad = "spec({})\nfeature(\"a\", {\n  expect() { 1 == 1 },\n  checkData(`<x/>`)\n})\n";
        let problems = js_problems(path, bad);
        assert_eq!(problems.len(), 1, "{problems:?}");
        assert_eq!(
            (problems[0].rule.as_str(), problems[0].line),
            (JS_RULE, 4),
            "{problems:?}"
        );
        assert_eq!(problems[0].skill.as_deref(), Some(SPEC_SKILL));
        let (_, section) = SPEC_SKILL.split_once('#').unwrap();
        let skill = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/skill/moqui-specs.md")).unwrap();
        assert!(skill.contains(&format!("\n## {section}\n")));
    }

    /// The JavaScript files git tracks in `dir`, a repository or a directory of one, by path; `None` when git does not
    /// answer (no git, or not a checkout). git runs isolated from the desktop's settings and never prompts.
    fn tracked_js(dir: &std::path::Path) -> Option<Vec<std::path::PathBuf>> {
        let out = std::process::Command::new("git")
            .arg("-C")
            .arg(dir)
            .args(["-c", "credential.helper=", "ls-files", "-z", "--", "*.js"])
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_ASKPASS", "false")
            .output()
            .ok()
            .filter(|out| out.status.success())?;
        Some(
            String::from_utf8_lossy(&out.stdout)
                .split('\0')
                .filter(|name| !name.is_empty())
                .map(|name| dir.join(name))
                .collect(),
        )
    }

    /// No committed JavaScript file of the components is a `js.syntax` error: each spec as the harness reads it, each
    /// script and browser file, so propose_edit never refuses a change set that touches one. The files are the ones git
    /// tracks: this repository's components, and each add-on's own repository (linked or cloned). Skipped outside a git
    /// checkout (a source release).
    #[test]
    fn no_committed_javascript_file_is_a_syntax_problem() {
        let components = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let Some(mut files) = tracked_js(&components) else {
            return;
        };
        if let Ok(addons) = std::fs::read_dir(components.join("addon")) {
            for addon in addons.flatten() {
                if addon.path().join(".git").exists() {
                    files.extend(tracked_js(&addon.path()).unwrap_or_default());
                }
            }
        }
        let mut problems = Vec::new();
        for path in &files {
            let Ok(text) = std::fs::read_to_string(path) else {
                continue;
            };
            problems.extend(
                js_problems(path, &text)
                    .into_iter()
                    .filter(|problem| problem.severity == Severity::Error)
                    .map(|problem| format!("{}:{}: {}", problem.path, problem.line, problem.message)),
            );
        }
        assert!(files.len() > 100, "{} files read", files.len());
        assert!(
            problems.is_empty(),
            "{} of {}:\n{}",
            problems.len(),
            files.len(),
            problems.join("\n")
        );
    }

    /// The upstream rule's sentence is in its skill section word for word (plans/archive/design-dev-aide.md 13.1).
    #[test]
    fn the_upstream_rule_is_in_its_skill_section() {
        let skill = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/skill/site-customizing.md")).unwrap();
        let (_, section) = UPSTREAM_SKILL.split_once('#').unwrap();
        let start = skill.find(&format!("\n## {section}\n")).expect("the section");
        let body = &skill[start + 1..];
        let body = &body[..body[3..].find("\n## ").map_or(body.len(), |end| end + 3)];
        assert!(body.contains("An edit to an upstream component is a fork that every upgrade fights."));
    }
}
