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

//! The High Level Test Scenarios (plans/archive/Dev-HEMP.md §7.5, §3.3, §3.4, P5): an end-to-end test of one story, a
//! file named for it, `scenario/<Story>.xml` (renamed with it), whose steps (`c` and four characters) follow the
//! story's activities in order, each with a `tests` link to the activity it tests. Create scenario writes a step for
//! each live activity of the story; a step is then edited, added below the last, moved up or down, deleted
//! (`delete#HempItem`'s tombstone) and restored, and its activities changed in the Links dialog (`add#HempLink`).
//!
//! **Save as spec** makes the scenario a spec skeleton in the scenario's component's acceptance suite,
//! `test/acceptance/<Story>.spec.js` (a High Level Test Scenario walks a story end to end, a complete scenario, which
//! AGENTS.md puts in the acceptance suite; the regression specs are the Low Level (Task) Test Scenarios), in the form
//! the service writer's Save as spec writes (`spec({})` and a `feature(...)` per case, [`crate::services`]): a header
//! saying what it is and how to run it, `spec({})`, and a feature for each live step named by its number and text. The
//! scenario's `spec` link and the spec's tags are written together in one change set ([`super::built::plan`]): the
//! scenario's tag line above `spec({})` and each step's tag line above the feature made for it (§3.4). A generated
//! feature is `ignore`d with the reason "not written yet" and an `expect` of `true`, so the spec parses, runs, and never
//! fails before its tests are written; the developer writes each feature's blocks and takes out
//! its `ignore`. Saving again adds a feature for each step the spec has no tag of yet, and leaves the features there.
//!
//! The component's specs are listed from its `test/` directory below the scenarios, each with its suite and the scenarios
//! that name it: the regression specs are its Low Level (Task) Test Scenarios, the acceptance specs include the
//! scenarios' own.

use std::collections::HashSet;
use std::path::Path;

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp::Reference;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde_json::{json, Value as Json};

use super::built::{self, Built, ContextFiles, Files, Text};
use super::changed::{Changed, Now};
use super::changes::{self, FileChange};
use super::items::{add_item, new_file_text, opt, set_attribute, Edit};
use super::links::has_link;
use super::process::{move_item_text, set_head_text, update_item_text, Kind};
use super::read::{header, tagged_references, Catalog};
use super::results::{self, Results};
use super::statements::file_path;
use super::{attr, child_text, esc, outline_of, qualified, set_of, story_path, written, Set};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_scenarios), get_scenarios)?;
    registry.service_function(moqui_core::service_location!(create_scenario), create_scenario)?;
    registry.service_function(moqui_core::service_location!(update_scenario), update_scenario)?;
    registry.service_function(
        moqui_core::service_location!(create_scenario_step),
        create_scenario_step,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_scenario_step),
        update_scenario_step,
    )?;
    registry.service_function(moqui_core::service_location!(move_scenario_step), move_scenario_step)?;
    registry.service_function(moqui_core::service_location!(save_scenario_spec), save_scenario_spec)
}

/// A High Level Test Scenario: a head of its description and links, and its steps, as a Process Outline is.
pub(crate) const SCENARIO: Kind = Kind {
    dir: "scenario",
    root: "test-scenario",
    what: "test scenario",
    param: "scenario",
    heads: &[],
    item: "step",
    prefix: 'c',
    item_param: "stepId",
    order: &["description", "link", "step"],
};

// ---------------------------------------------------------------------------------------------------------------------
// The scenario's texts.

/// A step of a new scenario: its id, its text, and the activity it tests as the file writes it.
#[derive(Clone, Debug)]
pub(crate) struct NewStep {
    pub id: String,
    pub text: String,
    pub activity: String,
}

/// A step's XML: its text, and its `tests` link to `activity` (as the file writes it) when one is given, put in as one
/// element so the step is laid out with its link.
pub(crate) fn step_xml(id: &str, text: &str, activity: &str) -> String {
    let mut xml = format!("<step id=\"{}\"><text>{}</text>", attr(id), esc(text.trim()));
    if !activity.is_empty() {
        xml.push_str(&format!("<link type=\"tests\" ref=\"{}\"/>", attr(activity)));
    }
    xml.push_str("</step>");
    xml
}

/// A new scenario of the story `story` (as the file writes it): its title, and a step for each of `steps` with its
/// `tests` link.
///
/// # Errors
///
/// Returns an error when a step has no text.
pub(crate) fn new_scenario_text(story: &str, title: &str, steps: &[NewStep]) -> Result<String, LibError> {
    let mut text = new_file_text("test-scenario", &[("story", story), ("title", title.trim())]);
    for step in steps {
        text = add_step_text(&text, &step.id, &step.text, &step.activity, None)?;
    }
    Ok(text)
}

/// `text`, a scenario, with the step `id` (its text, and its `tests` link when `activity` is not empty) below the step
/// `after`, else at the end.
///
/// # Errors
///
/// Returns an error when the step has no text, or `after` is not there.
pub(crate) fn add_step_text(
    text: &str,
    id: &str,
    body: &str,
    activity: &str,
    after: Option<&str>,
) -> Result<String, LibError> {
    if body.trim().is_empty() {
        return Err(LibError::new("write the step: what the actor does and what is checked"));
    }
    add_item(
        Some(text),
        SCENARIO.root,
        &[],
        None,
        after.filter(|after| !after.is_empty()),
        &step_xml(id, body, activity),
    )
}

// ---------------------------------------------------------------------------------------------------------------------
// The spec.

/// A step a spec gets a feature for: its id, its number among the scenario's live steps and its text.
#[derive(Clone, Debug)]
pub(crate) struct SpecStep {
    pub id: String,
    pub number: usize,
    pub text: String,
}

/// The head of a new spec of the scenario `scenario` (with its component) titled `title`, whose spec is named `name`:
/// what it is, how its features are written and how it runs, then `spec({})`, above which the scenario's tag goes.
pub(crate) fn spec_head(scenario: &Reference, title: &str, name: &str) -> String {
    let component = scenario.component.as_deref().unwrap_or_default();
    format!(
        "// The High Level Test Scenario {} ({scenario}): a feature for each of its steps, made by Save as spec in\n\
         // Dev AIDE (Review › Test Scenario). A feature is ignored until its test is written: write its when and then,\n\
         // or its expect, and take out its ignore line.\n\
         // Run: ./moq accept {component} --spec {name}\n\
         spec({{}})\n",
        crate::services::comment_text(title)
    )
}

/// The feature of a step: named by its number and text, ignored until its test is written, with an `expect` that holds.
pub(crate) fn feature_text(step: &SpecStep) -> String {
    let name = format!(
        "{}. {}",
        step.number,
        step.text.split_whitespace().collect::<Vec<_>>().join(" ")
    );
    format!(
        "feature({}, {{\n    ignore: \"not written yet\",\n    expect() {{\n        true\n    }},\n}})\n",
        crate::services::js(&json!(name))
    )
}

/// `base` (a spec's text) with a feature for each of `steps` at its end, each after a blank line with the tag naming the
/// step (`scenario`, with its component, and the step's id) on the line above it. `file_name` is the spec's.
pub(crate) fn with_features(base: &str, file_name: &str, scenario: &Reference, steps: &[SpecStep]) -> String {
    let mut text = base.trim_end().to_string();
    text.push('\n');
    for step in steps {
        text.push('\n');
        let line = text.lines().count() + 1;
        text.push_str(&feature_text(step));
        let reference = Reference {
            id: Some(step.id.clone()),
            ..scenario.clone()
        };
        text = built::tag_code(&text, file_name, &reference.to_string(), Some(line));
    }
    text
}

/// The changes of Save as spec: the scenario `hemp` (a file of `component`, whose reference is `scenario`) with its
/// `spec` link to `artifact`, and the spec `existing` at `spec` (a new one, `None`, made with `title`'s head) with a
/// feature for each of `steps` its tags do not name yet, the scenario's tag above `spec({})`. A spec there already is
/// refused unless the scenario links it or its tag names the scenario: Save as spec does not write into a spec of
/// another's. Answers the changes and how many features were added.
///
/// # Errors
///
/// Returns the refusal, or one of [`built::plan`]'s.
#[allow(clippy::too_many_arguments)]
pub(crate) fn plan_spec(
    hemp: &Text,
    component: &str,
    scenario: &Reference,
    title: &str,
    steps: &[SpecStep],
    spec: &Text,
    existing: bool,
    artifact: &str,
) -> Result<(Vec<FileChange>, usize), LibError> {
    let name = spec
        .relative
        .rsplit('/')
        .next()
        .unwrap_or(&spec.relative)
        .trim_end_matches(".spec.js")
        .to_string();
    let file_name = format!("{name}.spec.js");
    let built = Built::Artifact(artifact.to_string());
    let tags: HashSet<String> = if existing {
        tagged_references(&spec.text)
            .into_iter()
            .map(|(_, reference)| reference)
            .collect()
    } else {
        HashSet::new()
    };
    if existing {
        let linked = has_link(&outline_of(&hemp.text)?, component, None, "spec", &built.target())?;
        if !linked && !tags.contains(&scenario.to_string()) {
            return Err(LibError::new(format!(
                "{} is there already and is not this scenario's spec: name another spec",
                spec.relative
            )));
        }
    }
    let missing: Vec<SpecStep> = steps
        .iter()
        .filter(|step| {
            !tags.contains(
                &Reference {
                    id: Some(step.id.clone()),
                    ..scenario.clone()
                }
                .to_string(),
            )
        })
        .cloned()
        .collect();
    let base = if existing {
        spec.text.clone()
    } else {
        spec_head(scenario, title, &name)
    };
    let new = with_features(&base, &file_name, scenario, &missing);
    let target = Text {
        text: new.clone(),
        ..spec.clone()
    };
    let mut changes = built::plan(hemp, component, None, "spec", &built, &target, None, scenario)?;
    if existing && new != spec.text && !changes.iter().any(|change| change.relative == spec.relative) {
        changes.push(FileChange::update(
            &spec.root_id,
            &spec.relative,
            spec.base.as_deref().unwrap_or_default(),
            new,
        ));
    }
    Ok((changes, missing.len()))
}

// ---------------------------------------------------------------------------------------------------------------------
// Reading.

/// The `tests` links of a step, each with its component.
pub(crate) fn tests_of(node: &OutlineNode, component: &str) -> Vec<String> {
    node.children
        .iter()
        .filter(|link| link.name == "link" && link.attr("type") == Some("tests"))
        .filter_map(|link| link.attr("ref"))
        .map(|value| qualified(value, component).map_or_else(|| value.to_string(), |r| r.to_string()))
        .collect()
}

/// The `spec` links of a scenario: index ids.
pub(crate) fn specs_of(outline: &OutlineNode) -> Vec<String> {
    outline
        .children
        .iter()
        .filter(|link| link.name == "link" && link.attr("type") == Some("spec"))
        .filter_map(|link| link.attr("artifact").map(str::to_string))
        .collect()
}

/// A spec's index id as a path in its component (`script:component://my-site/test/X.spec.js` is `test/X.spec.js`),
/// `None` for one of another component.
pub(crate) fn spec_path(artifact: &str, component: &str) -> Option<String> {
    artifact
        .strip_prefix(&format!("script:component://{component}/"))
        // a spec of the component's test/ only: a link is text in a file, never a way out of the component
        .filter(|path| {
            path.starts_with("test/")
                && path.ends_with(".spec.js")
                && !path
                    .split('/')
                    .any(|segment| segment.is_empty() || segment == "." || segment == "..")
        })
        .map(str::to_string)
}

/// A spec of the component, a Low Level (Task) Test Scenario: its path in the component (`test/X.spec.js`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SpecFile {
    pub path: String,
    /// `regression`, `acceptance` or `proofs`.
    pub suite: &'static str,
    /// A client spec (`test/client/`, `test/acceptance/client/`).
    pub client: bool,
}

/// The most specs listed of a component.
const SPEC_LIMIT: usize = 500;

/// The specs under the component directory `dir`'s `test/`, by path, at most [`SPEC_LIMIT`]: the regression suite
/// (`test/`, `test/client/`), the acceptance suite (`test/acceptance/`) and the security proofs (`test/proofs/`).
pub(crate) fn spec_files(dir: &Path) -> Vec<SpecFile> {
    let mut found = Vec::new();
    let mut stack = vec![(dir.join("test"), "test".to_string())];
    while let Some((at, relative)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&at) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name.starts_with('.') {
                continue;
            }
            let path = format!("{relative}/{name}");
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                if path.matches('/').count() < 4 {
                    stack.push((entry.path(), path));
                }
            } else if name.ends_with(".spec.js") && found.len() < SPEC_LIMIT {
                let suite = if path.starts_with("test/acceptance/") {
                    "acceptance"
                } else if path.starts_with("test/proofs/") {
                    "proofs"
                } else {
                    "regression"
                };
                found.push(SpecFile {
                    client: path.contains("/client/"),
                    path,
                    suite,
                });
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

/// A scenario as a row of the list: its name, title, story (with its component and title), live step count, how many of
/// its steps' links are changed since, what the last runs say of its steps, its specs (each index id with its path in the
/// component, whether it is there and how it is run), and its hash.
fn scenario_row(
    catalog: &Catalog<'_>,
    ran: &Results<'_>,
    set: &Set,
    name: &str,
    outline: &OutlineNode,
    hash: &str,
) -> Json {
    let story = outline
        .attr("story")
        .and_then(|value| qualified(value, &set.component))
        .map(|story| story.to_string())
        .unwrap_or_default();
    let story_title = Reference::parse(&story)
        .and_then(|story| {
            story
                .component
                .clone()
                .map(|component| catalog.title(&component, &format!("{}.xml", story.path)))
        })
        .unwrap_or_default();
    let specs: Vec<Json> = specs_of(outline)
        .into_iter()
        .map(|artifact| {
            let path = spec_path(&artifact, &set.component);
            let exists = path
                .as_ref()
                .is_some_and(|path| set.component_dir().join(path).is_file());
            let command = path.as_ref().filter(|_| exists).map(|path| {
                let offline = path.contains("/client/")
                    && std::fs::read_to_string(set.component_dir().join(path))
                        .is_ok_and(|text| moqui_devkit::testkit::spec_offline(&text));
                results::command(&set.component, path, offline)
            });
            json!({"artifact": artifact, "path": path.unwrap_or_default(), "exists": exists,
                "command": command.unwrap_or_default()})
        })
        .collect();
    let spec_text = specs
        .iter()
        .map(|spec| {
            let shown = spec["path"]
                .as_str()
                .filter(|path| !path.is_empty())
                .unwrap_or_else(|| spec["artifact"].as_str().unwrap_or_default());
            if spec["exists"] == json!(true) {
                shown.to_string()
            } else {
                format!("{shown} (not there)")
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    json!({
        "name": name, "title": outline.attr("title").filter(|title| !title.is_empty()).unwrap_or(name),
        "description": child_text(outline, "description"),
        "reference": format!("{}:scenario/{name}", set.component),
        "path": set.relative(&format!("scenario/{name}.xml")), "hash": hash,
        "story": story, "storyTitle": story_title,
        "stepCount": outline.children.iter()
            .filter(|node| node.name == "step" && node.attr("removed") != Some("true")).count(),
        "specs": specs, "specText": spec_text,
        "changed": Changed::of(&Now::default(), catalog, outline, &set.component).all(),
        "resultsText": results::steps_text(&ran.of_set(set, name, outline)),
    })
}

// hemp: dev-aide:outline/TestScenarios
/// `get#HempScenarios`: a component's High Level Test Scenarios, each with its story, step count and spec; the stories
/// with no scenario yet (Create scenario's choices); with `scenario`, its steps in order (each with the activities it
/// tests, whether the spec has its tag, and its result by the last runs, [`super::results`]) and its removed ones; and
/// the component's specs, its Low Level (Task) Test Scenarios, from its `test/` directory, each with the scenarios that
/// name it.
fn get_scenarios(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let asked = match text(parameters, "scenario") {
        asked if asked.trim().is_empty() => String::new(),
        asked => super::file_ref(&file_path("scenario", &asked, "test scenario")?)
            .trim_start_matches("scenario/")
            .to_string(),
    };
    let ran = Results::new(ec);
    let mut rows = Vec::new();
    let mut shown = None;
    for name in super::names_in(&set, "scenario") {
        let path = format!("scenario/{name}.xml");
        let Some(loaded) = super::read_file(&context, &set, &path)? else {
            continue;
        };
        match outline_of(&loaded.text) {
            Ok(outline) => {
                let row = scenario_row(&catalog, &ran, &set, &name, &outline, &loaded.hash);
                if name == asked {
                    shown = Some((row.clone(), outline));
                }
                rows.push(row);
            }
            Err(err) => {
                // one file that does not read is named and the rest listed (AGENTS.md, failure tolerance)
                tracing::error!("HEMP scenarios: {}:{path} does not read: {err}", set.component);
                rows.push(json!({"name": name, "title": name, "error": err.to_string(), "stepCount": 0}));
            }
        }
    }
    let tested: HashSet<String> = rows
        .iter()
        .filter_map(|row| row["story"].as_str().map(str::to_string))
        .collect();
    let stories: Vec<Json> = catalog
        .stories(&set.component)
        .iter()
        .filter_map(|path| {
            let name = super::file_ref(path).trim_start_matches("story/").to_string();
            (!tested.contains(&format!("{}:story/{name}", set.component)))
                .then(|| json!({"name": name, "title": catalog.title(&set.component, path)}))
        })
        .collect();
    let specs: Vec<Json> = spec_files(&set.component_dir())
        .into_iter()
        .map(|spec| {
            let artifact = format!("script:component://{}/{}", set.component, spec.path);
            let naming: Vec<String> = rows
                .iter()
                .filter(|row| {
                    row["specs"]
                        .as_array()
                        .is_some_and(|specs| specs.iter().any(|named| named["artifact"] == json!(artifact)))
                })
                .filter_map(|row| row["name"].as_str().map(str::to_string))
                .collect();
            json!({
                "path": spec.path, "rootPath": if set.dir.is_empty() { spec.path.clone() } else { format!("{}/{}", set.dir, spec.path) },
                "name": spec.path.rsplit('/').next().unwrap_or_default().trim_end_matches(".spec.js"),
                "suite": spec.suite, "client": spec.client, "artifact": artifact,
                "scenarios": naming, "scenariosText": naming.join(", "),
            })
        })
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("path".into(), Value::string(set.relative("scenario/")));
    out.insert("scenarios".into(), json_value(&rows));
    out.insert("stories".into(), json_value(&stories));
    out.insert("specs".into(), json_value(&specs));
    out.insert("scenario".into(), Value::string(&asked));
    out.insert("resultsShown".into(), Value::Bool(results::shown_for(&set)));
    if let Some((file, outline)) = shown {
        // the tags of the scenario's spec, which say which steps have their feature
        let tags: HashSet<String> = file["specs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|spec| spec["path"].as_str().filter(|path| !path.is_empty()))
            .filter_map(|path| std::fs::read_to_string(set.component_dir().join(path)).ok())
            .flat_map(|text| tagged_references(&text).into_iter().map(|(_, reference)| reference))
            .collect();
        let has_spec = !tags.is_empty();
        let changed = Changed::of(&Now::default(), &catalog, &outline, &set.component);
        let mut of_steps = ran.of_set(&set, &asked, &outline).into_iter();
        let mut live = Vec::new();
        let mut removed = Vec::new();
        for node in outline.children.iter().filter(|node| node.name == "step") {
            let id = node.attr("id").unwrap_or_default();
            let reference = format!("{}:scenario/{asked}#{id}", set.component);
            let tests = tests_of(node, &set.component);
            let sentences: Vec<String> = tests
                .iter()
                .map(|activity| {
                    Reference::parse(activity)
                        .and_then(|activity| catalog.activity_text(&activity))
                        .unwrap_or_else(|| format!("{activity} (not there)"))
                })
                .collect();
            let is_removed = node.attr("removed") == Some("true");
            let mut row = json!({
                "number": live.len() + 1, "id": id, "reference": reference, "text": child_text(node, "text"),
                "tests": tests, "testsText": if sentences.is_empty() { "none yet".to_string() } else { super::join_sentences(&sentences) },
                "inSpec": tags.contains(&reference),
                "inSpecText": if !has_spec { "" } else if tags.contains(&reference) { "yes" } else { "not yet" },
                "removed": is_removed, "changed": changed.item(id),
            });
            if is_removed {
                removed.push(row);
            } else {
                if let Some(step) = of_steps.next() {
                    row["result"] = json!(step.result);
                    row["specPath"] = json!(step.spec_path);
                }
                live.push(row);
            }
        }
        out.insert("file".into(), json_value(&file));
        out.insert("steps".into(), json_value(&live));
        out.insert("removedSteps".into(), json_value(&removed));
    }
    Ok(out)
}

/// The scenario file of the parameters' `scenario`, read, with its hash checked (`hash`).
fn scenario_edit(context: &Context, parameters: &Parameters) -> Result<Edit, LibError> {
    let path = file_path("scenario", &text(parameters, "scenario"), "test scenario")?;
    let edit = Edit::of(context, parameters, &path)?;
    edit.require()?;
    Ok(edit)
}

/// An answer that nothing changed.
fn unchanged() -> Parameters {
    let mut out = Parameters::new();
    out.insert("saved".into(), Value::List(Vec::new()));
    out.insert("problems".into(), Value::List(Vec::new()));
    out
}

// hemp: dev-aide:outline/TestScenarios#e1wq8
/// `create#HempScenario`: Create scenario from a story of the component: `scenario/<Story>.xml` with the story, a title
/// (the story's when none is given) and a step for each live activity of the story, in order, its text the activity's
/// sentence and its `tests` link to it. Refused when the story has a scenario already.
fn create_scenario(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let set = set_of(&context, parameters)?;
    let story = story_path(&text(parameters, "story"))?;
    let name = super::file_ref(&story).trim_start_matches("story/").to_string();
    let path = format!("scenario/{name}.xml");
    if super::read_file(&context, &set, &path)?.is_some() {
        return Err(LibError::new(format!(
            "{}:scenario/{name} is there already: open it",
            set.component
        )));
    }
    super::require_file(&context, &set, &story)?;
    let catalog = Catalog::new(&context, &set);
    let mut taken = HashSet::new();
    let mut steps = Vec::new();
    for row in catalog
        .rows(&set.component, &story)
        .iter()
        .filter(|row| row.kind == "activity" && !row.removed && !row.id.is_empty())
    {
        let id = super::ids::new_id('c', &taken)?;
        taken.insert(id.clone());
        steps.push(NewStep {
            id,
            text: if row.text.is_empty() {
                row.action.clone()
            } else {
                row.text.clone()
            },
            activity: format!("{}#{}", super::file_ref(&story), row.id),
        });
    }
    let title = match text(parameters, "title") {
        title if title.trim().is_empty() => catalog.title(&set.component, &story),
        title => title,
    };
    let new = new_scenario_text(super::file_ref(&story), &title, &steps)?;
    let mut out = changes::commit(
        &context,
        vec![FileChange::create(&set.root_id, &set.relative(&path), new)],
    )?;
    out.insert("scenario".into(), Value::string(&name));
    out.insert(
        "reference".into(),
        Value::string(format!("{}:scenario/{name}", set.component)),
    );
    out.insert(
        "stepCount".into(),
        Value::I64(i64::try_from(steps.len()).unwrap_or_default()),
    );
    Ok(out)
}

/// `update#HempScenario`: a scenario's title and description, those given.
fn update_scenario(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = scenario_edit(&context, parameters)?;
    let mut current = edit.require()?.to_string();
    if let Some(title) = opt(parameters, "title") {
        current = set_attribute(&current, &[], "title", &title)?;
    }
    if let Some(description) = opt(parameters, "description") {
        current = set_head_text(&SCENARIO, &current, "description", &description)?;
    }
    if current == edit.require()? {
        return Ok(unchanged());
    }
    edit.save(&context, current)
}

// hemp: dev-aide:outline/TestScenarios#e6hz4
/// `create#HempScenarioStep`: a step below the step `after` or at the end, with a `tests` link to `activity` when one
/// is given; the answer's `id` names it.
fn create_scenario_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = scenario_edit(&context, parameters)?;
    let body = text(parameters, "text");
    let activity = match text(parameters, "activity") {
        activity if activity.trim().is_empty() => String::new(),
        activity => {
            let reference = qualified(&activity, &edit.set.component)
                .filter(|reference| reference.id.is_some() && reference.dir() == Some("story"))
                .ok_or_else(|| LibError::new(format!("{activity} is no activity reference (story/Name#id)")))?;
            super::links::target_exists(&context, &edit.set, &reference)?;
            written(&reference, &edit.set.component)
        }
    };
    let id = edit.new_id(&context, 'c')?;
    let after = text(parameters, "after");
    let new = add_step_text(edit.require()?, &id, &body, &activity, Some(after.as_str()))?;
    let mut out = edit.save(&context, new)?;
    out.insert("id".into(), Value::string(id));
    Ok(out)
}

// hemp: dev-aide:outline/TestScenarios#e6hz4
/// `update#HempScenarioStep`: a step's text.
fn update_scenario_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = scenario_edit(&context, parameters)?;
    let new = update_item_text(
        &SCENARIO,
        edit.require()?,
        &text(parameters, "stepId"),
        opt(parameters, "text").as_deref(),
        None,
    )?;
    if new == edit.require()? {
        return Ok(unchanged());
    }
    edit.save(&context, new)
}

/// `move#HempScenarioStep`: a step one place up or down.
fn move_scenario_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = scenario_edit(&context, parameters)?;
    let new = move_item_text(
        &SCENARIO,
        edit.require()?,
        &text(parameters, "stepId"),
        &text(parameters, "direction"),
    )?;
    if new == edit.require()? {
        return Ok(unchanged());
    }
    edit.save_moved(&context, new)
}

// hemp: dev-aide:outline/TestScenarios#e2s7j
/// `save#HempScenarioSpec`: Save as spec ([`plan_spec`]): the acceptance spec `test/acceptance/<spec>.spec.js` of the
/// scenario's component
/// (`spec`, the scenario's name when not given) made or added to, with a feature for each live step it has no tag of yet,
/// and the scenario's `spec` link, in one change set. `hash` is the scenario's as read. Answers the change set's
/// out-parameters with the spec's `specPath` (in its root), `artifact` and `featureCount`, the features added.
fn save_scenario_spec(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::Extend)?;
    let _authz = ec.disable_authz();
    let edit = scenario_edit(&context, parameters)?;
    let set = &edit.set;
    let loaded = edit
        .loaded
        .as_ref()
        .ok_or_else(|| LibError::new("the scenario is not there"))?;
    let outline = outline_of(&loaded.text)?;
    if outline.name != "test-scenario" {
        return Err(LibError::new(format!("{} is no test scenario", edit.path)));
    }
    let scenario_name = super::file_ref(&edit.path).trim_start_matches("scenario/").to_string();
    let name = match text(parameters, "spec") {
        name if name.trim().is_empty() => scenario_name.clone(),
        name => name.trim().trim_end_matches(".spec.js").to_string(),
    };
    if !super::valid_name(&name) {
        return Err(LibError::new(format!(
            "{name} is no spec name: letters, digits, - and _"
        )));
    }
    let in_component = format!("test/acceptance/{name}.spec.js");
    let relative = if set.dir.is_empty() {
        in_component.clone()
    } else {
        format!("{}/{in_component}", set.dir)
    };
    let artifact = format!("script:component://{}/{in_component}", set.component);
    let files = ContextFiles(&context);
    files
        .writable(&set.root_id, &relative)
        .map_err(|why| LibError::new(format!("the spec {relative} may not be written here ({why})")))?;
    let existing = files.read(&set.root_id, &relative)?;
    let spec = match &existing {
        Some(found) => Text::read(&set.root_id, &relative, found),
        None => Text {
            root_id: set.root_id.clone(),
            relative: relative.clone(),
            base: None,
            text: String::new(),
        },
    };
    let steps: Vec<SpecStep> = outline
        .children
        .iter()
        .filter(|node| node.name == "step" && node.attr("removed") != Some("true"))
        .enumerate()
        .map(|(at, node)| SpecStep {
            id: node.attr("id").unwrap_or_default().to_string(),
            number: at + 1,
            text: child_text(node, "text"),
        })
        .collect();
    let scenario = Reference {
        component: Some(set.component.clone()),
        path: format!("scenario/{scenario_name}"),
        id: None,
    };
    let title = outline
        .attr("title")
        .filter(|title| !title.is_empty())
        .unwrap_or(&scenario_name)
        .to_string();
    let hemp = Text::read(&set.root_id, &set.relative(&edit.path), loaded);
    let (changes, added) = plan_spec(
        &hemp,
        &set.component,
        &scenario,
        &title,
        &steps,
        &spec,
        existing.is_some(),
        &artifact,
    )?;
    let mut out = built::commit_or_none(&context, changes)?;
    out.insert("specPath".into(), Value::string(&relative));
    out.insert("specRootId".into(), Value::string(&set.root_id));
    out.insert("artifact".into(), Value::string(&artifact));
    out.insert(
        "featureCount".into(),
        Value::I64(i64::try_from(added).unwrap_or_default()),
    );
    Ok(out)
}

#[cfg(test)]
#[path = "scenario_tests.rs"]
mod tests;
