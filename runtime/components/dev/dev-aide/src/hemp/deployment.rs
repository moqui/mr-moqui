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

//! The Deployment and Migration Plan (plans/archive/Dev-HEMP.md H38): `deployment/<Name>.xml`, the environments (a
//! name, what it is for, notes; ids `e` and four characters), the migration items (what comes from the old source, how,
//! and how it is checked; ids `m`; to which entity or field, `maps`, and by which service or data file, `implements`
//! with its tag) and the steps of the cut-over in order (who does it, `actors`, as an activity's; ids `c`; and the
//! activity a step serves, `serves`, a link that carries a pin). A plan names no password, key or token: the check
//! warns on what looks like one (`moqui_devkit::hemp::secret`).
//!
//! Its file is one of [`super::sections`]. A delete is `delete#HempItem`'s tombstone, a `maps` or `serves` link
//! `add#HempLink`, a built-for link `link#HempBuilt`, and Rename `move#HempFile`.

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::hemp;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde_json::{json, Value as Json};

use super::process::{self, Kind};
use super::read::{actors_of, header, Catalog};
use super::sections::{self, asked, files, Section};
use super::{child_text, set_of, Set};
use crate::tier::Tier;
use crate::workspace::{json_value, Context};

// hemp: dev-aide:outline/DeploymentPlans
pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(
        moqui_core::service_location!(get_deployment_plans),
        get_deployment_plans,
    )?;
    registry.service_function(
        moqui_core::service_location!(create_deployment_plan),
        create_deployment_plan,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_deployment_plan),
        update_deployment_plan,
    )?;
    registry.service_function(moqui_core::service_location!(create_environment), create_environment)?;
    registry.service_function(moqui_core::service_location!(update_environment), update_environment)?;
    registry.service_function(moqui_core::service_location!(move_environment), move_environment)?;
    registry.service_function(
        moqui_core::service_location!(create_migration_item),
        create_migration_item,
    )?;
    registry.service_function(
        moqui_core::service_location!(update_migration_item),
        update_migration_item,
    )?;
    registry.service_function(moqui_core::service_location!(move_migration_item), move_migration_item)?;
    registry.service_function(moqui_core::service_location!(create_cutover_step), create_cutover_step)?;
    registry.service_function(moqui_core::service_location!(update_cutover_step), update_cutover_step)?;
    registry.service_function(moqui_core::service_location!(move_cutover_step), move_cutover_step)
}

/// A plan's file, with its cut-over steps as its items.
pub(crate) const KIND: Kind = Kind {
    dir: "deployment",
    root: "deployment-plan",
    what: "deployment plan",
    param: "plan",
    heads: &[],
    item: "step",
    prefix: 'c',
    item_param: "stepId",
    order: &["description", "environment", "migration", "step"],
};

/// The plan's file with its environments, and with its migration items, as its items.
const ENVIRONMENTS_KIND: Kind = Kind {
    item: "environment",
    prefix: 'e',
    item_param: "environmentId",
    ..KIND
};
const MIGRATION_KIND: Kind = Kind {
    item: "migration",
    prefix: 'm',
    item_param: "migrationId",
    ..KIND
};

/// Its environments.
pub(crate) const ENVIRONMENTS: Section = Section {
    kind: &ENVIRONMENTS_KIND,
    what: "environment",
    title: true,
    texts: &["text", "notes"],
    actors: false,
};

/// Its migration items.
pub(crate) const MIGRATION: Section = Section {
    kind: &MIGRATION_KIND,
    what: "migration item",
    title: true,
    texts: &["text", "check"],
    actors: false,
};

/// Its cut-over steps.
pub(crate) const STEPS: Section = Section {
    kind: &KIND,
    what: "step",
    title: false,
    texts: &["text"],
    actors: true,
};

/// Whether a row's links have one of the type `name`.
fn has(row: &Json, name: &str) -> bool {
    row["links"]
        .as_array()
        .is_some_and(|links| links.iter().any(|link| link["type"] == json!(name)))
}

/// The items of a plan: its environments, its migration items and its steps, removed ones too.
fn items(catalog: &Catalog<'_>, set: &Set, name: &str, outline: &OutlineNode) -> [Vec<Json>; 3] {
    [&ENVIRONMENTS, &MIGRATION, &STEPS].map(|section| sections::rows(section, catalog, set, name, outline))
}

/// A plan as a row of the list: its items counted, how many of its migration items something does, and how many of its
/// links to activities are changed since.
fn file_row(set: &Set, name: &str, outline: &OutlineNode, hash: &str, items: &[Vec<Json>; 3]) -> Json {
    let [environments, migrations, steps] = items.each_ref().map(|rows| sections::only(rows, false));
    json!({
        "name": name, "title": outline.attr("title").unwrap_or(name),
        "description": child_text(outline, "description"),
        "reference": format!("{}:{}/{name}", set.component, KIND.dir),
        "path": set.relative(&format!("{}/{name}.xml", KIND.dir)), "hash": hash,
        "environmentCount": environments.len(), "migrationCount": migrations.len(),
        "migrationMade": migrations.iter().filter(|row| has(row, "implements")).count(),
        "stepCount": steps.len(),
        "changed": steps.iter().filter_map(|row| row["changed"].as_u64()).sum::<u64>(),
    })
}

/// `get#HempDeploymentPlans`: a component's Deployment and Migration Plans, each with its items counted; with `plan`,
/// that plan's environments, migration items and steps in order, its removed ones, and the actors a step may name.
fn get_deployment_plans(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let asked = asked(&KIND, parameters)?;
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("path".into(), Value::string(set.relative(&format!("{}/", KIND.dir))));
    out.insert("plan".into(), Value::string(&asked));
    let mut rows = Vec::new();
    for (name, read) in files(&KIND, &context, &set)? {
        let (outline, hash) = match read {
            Ok(read) => read,
            Err(row) => {
                rows.push(row);
                continue;
            }
        };
        let items = items(&catalog, &set, &name, &outline);
        let row = file_row(&set, &name, &outline, &hash, &items);
        if name == asked {
            out.insert("file".into(), json_value(&row));
            for (list, rows) in ["environments", "migrations", "steps"].iter().zip(&items) {
                out.insert((*list).into(), json_value(&sections::only(rows, false)));
            }
            let removed: Vec<Json> = items.iter().flat_map(|rows| sections::only(rows, true)).collect();
            out.insert("removedItems".into(), json_value(&removed));
            out.insert("actors".into(), json_value(&actor_choices(&catalog, &set, &items[2])));
        }
        rows.push(row);
    }
    out.insert("files".into(), json_value(&rows));
    Ok(out)
}

/// The actors a step may name, by name: those of the component's `actors.xml`, and any other its `steps` name now.
fn actor_choices(catalog: &Catalog<'_>, set: &Set, steps: &[Json]) -> Vec<Json> {
    let mut actors: Vec<(String, String)> = catalog
        .outline(&set.component, "actors.xml")
        .map(|outline| actors_of(&outline))
        .unwrap_or_default()
        .into_iter()
        .filter(|actor| !actor.removed)
        .map(|actor| (actor.id, actor.name))
        .collect();
    let named = steps.iter().filter_map(|step| step["actors"].as_str());
    for actor in named.flat_map(str::split_whitespace) {
        if !actors.iter().any(|(id, _)| id == actor) {
            actors.push((actor.to_string(), catalog.actor_name(&set.component, actor)));
        }
    }
    actors.sort_by_cached_key(|(_, name)| name.to_lowercase());
    actors
        .into_iter()
        .map(|(id, name)| json!({"id": id, "name": name}))
        .collect()
}

/// The steps of the plans in scope that name the actor `id` of `component`, as [`super::read::activities_naming`] has
/// the activities: each its component, its plan as the `story` it is in, its reference and its text, marked `step`.
pub(crate) fn steps_naming(catalog: &Catalog<'_>, component: &str, id: &str) -> Vec<Json> {
    let mut found = Vec::new();
    for set in &catalog.sets {
        for name in super::names_in(set, KIND.dir) {
            let plan = format!("{}/{name}", KIND.dir);
            let Some(outline) = catalog.outline(&set.component, &format!("{plan}.xml")) else {
                continue;
            };
            let steps = outline.children.iter().filter(|node| node.name == KIND.item);
            for step in steps.filter(|node| node.attr("removed") != Some("true")) {
                let names = step.attr("actors").unwrap_or_default().split_whitespace().any(|token| {
                    let (owner, name) = token.split_once(':').unwrap_or((&set.component, token));
                    owner == component && hemp::actor_id(name) == id
                });
                if names {
                    let item = step.attr("id").unwrap_or_default();
                    found.push(json!({
                        "step": true, "component": set.component, "story": plan, "id": item,
                        "reference": format!("{}:{plan}#{item}", set.component), "sentence": child_text(step, "text"),
                    }));
                }
            }
        }
    }
    found
}

/// `create#HempDeploymentPlan`: a plan, `deployment/<name>.xml` named from its `title` when no `name` is given, with
/// its `description`.
fn create_deployment_plan(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    process::create_file(&KIND, ec, parameters)
}

/// `update#HempDeploymentPlan`: a plan's title and description, those given.
fn update_deployment_plan(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    process::update_file(&KIND, ec, parameters)
}

/// `create#HempEnvironment`: an environment: its name (`title`), what it is for (`text`) and `notes`.
fn create_environment(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    sections::create(&ENVIRONMENTS, ec, parameters)
}

/// `update#HempEnvironment`: an environment's name, what it is for and notes, those given.
fn update_environment(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    sections::update(&ENVIRONMENTS, ec, parameters)
}

/// `move#HempEnvironment`: an environment one place up or down.
fn move_environment(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    process::move_item(&ENVIRONMENTS_KIND, ec, parameters)
}

/// `create#HempMigrationItem`: a migration item: what comes from the old source (`title`), how (`text`) and how it is
/// checked (`check`).
fn create_migration_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    sections::create(&MIGRATION, ec, parameters)
}

/// `update#HempMigrationItem`: a migration item's title, text and check, those given.
fn update_migration_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    sections::update(&MIGRATION, ec, parameters)
}

/// `move#HempMigrationItem`: a migration item one place up or down.
fn move_migration_item(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    process::move_item(&MIGRATION_KIND, ec, parameters)
}

/// `create#HempCutoverStep`: a step of the cut-over (`text`) and who does it (`actors`, ids separated by spaces), below
/// the step `after` or at the end.
fn create_cutover_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    sections::create(&STEPS, ec, parameters)
}

/// `update#HempCutoverStep`: a step's text and actors, those given.
fn update_cutover_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    sections::update(&STEPS, ec, parameters)
}

/// `move#HempCutoverStep`: a step one place up or down.
fn move_cutover_step(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    process::move_item(&KIND, ec, parameters)
}
