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

//! Data Mapping (plans/archive/Dev-HEMP.md §7.3, §3.3): a read view by entity of every screen outline field and system
//! interface field that maps (`maps`, `hemp-maps`) to one of its fields. The links are read from the HEMP files of the
//! sets in scope (a worktree's too, which the index never reads); the artifact index, when it is built, says for an
//! indexed set whether each field is still in the model, or not verifiable when its package is not loaded (§3.5).
//! Bounded: at most
//! `limit` mappings, with `truncated`.

use std::collections::{BTreeMap, HashMap};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::autodoc::source::{DbSource, DocIndex};
use moqui_devkit::hemp::{owner, registry, Reference};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_lib::xml_edit::OutlineNode;
use serde_json::{json, Value as Json};

use super::read::{header, Catalog};
use super::{child_text, set_of};
use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_data_mapping), get_data_mapping)
}

/// The most mappings an answer holds.
const MAX_MAPPINGS: usize = 2_000;

/// One field's mapping to an entity field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Mapping {
    /// The entity's full name and the field's name, from the link's `field:<entity>.<field>`.
    pub entity: String,
    pub field: String,
    pub artifact: String,
    /// The outline or interface field it is from, with its component, and its label.
    pub from: String,
    pub label: String,
    /// The element of an outline it is under (its label), empty for an interface's.
    pub element: String,
    /// `outline` or `interface`, the file's title, and the field's line.
    pub kind: String,
    pub title: String,
    pub line: usize,
}

/// The mappings of a HEMP file's outline (`path` under `hemp/` of `component`): each live field of an outline or an
/// interface with a `maps` link to an entity field. A tombstone, and a field under one, maps nothing.
pub(crate) fn mappings_of(outline: &OutlineNode, component: &str, path: &str) -> Vec<Mapping> {
    let Some(file) = registry::file_of_root(&outline.name) else {
        return Vec::new();
    };
    if registry::item_of_element(&outline.name, "field").is_none() {
        return Vec::new();
    }
    let title = outline.attr("title").unwrap_or_default().to_string();
    let mut found = Vec::new();
    // (node, the label of the element it is under)
    let mut stack: Vec<(&OutlineNode, String)> = vec![(outline, String::new())];
    while let Some((node, element)) = stack.pop() {
        if node.attr("removed") == Some("true") {
            continue;
        }
        if node.name == "field" {
            let id = node.attr("id").unwrap_or_default();
            let from = Reference {
                component: Some(component.to_string()),
                path: super::file_ref(path).to_string(),
                id: Some(id.to_string()),
            };
            for link in node
                .children
                .iter()
                .filter(|link| link.name == "link" && link.attr("type") == Some("maps"))
            {
                let Some(artifact) = link.attr("artifact").map(str::trim) else {
                    continue;
                };
                let Some((entity, field)) = artifact.strip_prefix("field:").and_then(|rest| rest.rsplit_once('.'))
                else {
                    continue;
                };
                found.push(Mapping {
                    entity: entity.to_string(),
                    field: field.to_string(),
                    artifact: artifact.to_string(),
                    from: from.to_string(),
                    label: node
                        .attr("label")
                        .map(str::to_string)
                        .unwrap_or_else(|| child_text(node, "description")),
                    element: element.clone(),
                    kind: if file.kind == "outline" { "outline" } else { "interface" }.to_string(),
                    title: title.clone(),
                    line: link.line,
                });
            }
            continue;
        }
        let label = if node.name == "element" {
            node.attr("label").unwrap_or_default().to_string()
        } else {
            element.clone()
        };
        for child in node.children.iter().rev() {
            stack.push((child, label.clone()));
        }
    }
    found
}

/// Whether a mapped entity field is in the model, by the one rule the check and the trace use (§3.5, "Rules of the
/// walk": a link whose target is not loaded is "not verifiable", not broken).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FieldState {
    /// The index has the field.
    There,
    /// The index has the field's package but not the field: the link is broken.
    Broken,
    /// The field's package is not loaded (or its name does not tell one): nothing to check it against.
    Unverifiable,
}

impl FieldState {
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::There => "there",
            Self::Broken => "broken",
            Self::Unverifiable => "unverifiable",
        }
    }
}

/// The state of the field `artifact` names (`field:<entity>.<field>`), `found` saying whether the index has it. Whether
/// its owner is loaded ([`owner::owner_loaded`], the rule of `target_loaded`) is asked once an owner: `loaded` keeps the
/// answers by the owner's label (`package mantle.order`), so the fields of one package cost one bounded query.
pub(crate) fn field_state(
    index: &dyn DocIndex,
    artifact: &str,
    found: bool,
    loaded: &mut HashMap<String, Option<bool>>,
) -> FieldState {
    if found {
        return FieldState::There;
    }
    let of = owner::owner_of("id", artifact);
    let answer = match of.label() {
        Some(label) => *loaded.entry(label).or_insert_with(|| owner::owner_loaded(index, &of)),
        None => owner::owner_loaded(index, &of),
    };
    match answer {
        Some(true) => FieldState::Broken,
        _ => FieldState::Unverifiable,
    }
}

/// What the screen says after a mapped field in `state`: nothing when it is there.
pub(crate) fn state_text(state: FieldState, artifact: &str) -> String {
    match state {
        FieldState::There => String::new(),
        FieldState::Broken => "not in the model".to_string(),
        FieldState::Unverifiable => match owner::owner_of("id", artifact).label() {
            Some(owner) => format!("not verifiable: {owner} is not loaded"),
            None => "not verifiable".to_string(),
        },
    }
}

/// Whether `mapping`'s entity is the one asked for: its full name, or its short name when the asked has no package.
fn entity_matches(mapping: &Mapping, asked: &str) -> bool {
    asked.is_empty()
        || mapping.entity == asked
        || (!asked.contains('.') && mapping.entity.rsplit('.').next() == Some(asked))
}

// hemp: dev-aide:outline/DataMapping
/// `get#HempDataMapping`: Data Mapping by entity (§7.3): every outline and interface field of the sets in scope (the
/// component's first) that maps to a field of an entity, `entity` narrowing it (a full name, or a short one), at most
/// `limit` (500 by default) with `truncated`; each with the entity field, the HEMP field it is from (its label, its
/// element's, its file's title and kind), where it is written, and whether the field is in the model (`exists`, from
/// the index for an indexed set when it is built; null when not known or not verifiable, with `state` and `stateText`);
/// and the entities with their counts.
fn get_data_mapping(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let set = set_of(&context, parameters)?;
    let catalog = Catalog::new(&context, &set);
    let asked = text(parameters, "entity").trim().to_string();
    let limit = text(parameters, "limit")
        .trim()
        .parse::<usize>()
        .unwrap_or(500)
        .clamp(1, MAX_MAPPINGS);
    let mut sets: Vec<&super::Set> = catalog.sets.iter().collect();
    sets.sort_by_key(|other| other.component != set.component);
    let mut rows: Vec<(Mapping, &super::Set, String)> = Vec::new();
    let mut truncated = false;
    'sets: for other in sets {
        for path in super::hemp_files(other) {
            if !(path.starts_with("outline/") || path.starts_with("interface/")) || !path.ends_with(".xml") {
                continue;
            }
            let Some(outline) = catalog.outline(&other.component, &path) else {
                continue;
            };
            for mapping in mappings_of(&outline, &other.component, &path) {
                if !entity_matches(&mapping, &asked) {
                    continue;
                }
                if rows.len() >= limit {
                    truncated = true;
                    break 'sets;
                }
                rows.push((mapping, other, path.clone()));
            }
        }
    }
    rows.sort_by(|a, b| (&a.0.entity, &a.0.field, &a.0.from).cmp(&(&b.0.entity, &b.0.field, &b.0.from)));
    // whether each field is in the model: the index's, in one query, for the fields an indexed set's design names; a
    // field it lacks is broken only when its package is loaded (owner::target_loaded)
    let mut states: HashMap<String, FieldState> = HashMap::new();
    let asked_ids: Vec<String> = rows
        .iter()
        .filter(|(_, other, _)| other.indexed)
        .map(|(mapping, _, _)| mapping.artifact.clone())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    if !asked_ids.is_empty() && moqui_devkit::index::is_built(&context.factory) {
        use moqui_core::entity::Condition;
        let found = context.facade.find("moqui.devtools.DevArtifact").and_then(|find| {
            find.disable_authz()
                .condition(Condition::is_in(
                    "devArtifactId",
                    asked_ids.iter().map(|id| Value::string(id.as_str())).collect(),
                ))
                .select_field("devArtifactId")
                .list()
        });
        match found {
            Ok(found) => {
                let have: std::collections::HashSet<String> = found
                    .iter()
                    .filter_map(|row| row.get("devArtifactId").map(moqui_lib::object::to_plain_string))
                    .collect();
                let source = DbSource::new(std::sync::Arc::clone(&context.factory));
                let mut loaded = HashMap::new();
                for id in asked_ids {
                    let state = field_state(&source, &id, have.contains(&id), &mut loaded);
                    states.insert(id, state);
                }
            }
            Err(err) => tracing::error!("HEMP data mapping: the index was not read: {err}"),
        }
    }
    let mut entities: BTreeMap<String, (usize, std::collections::BTreeSet<String>)> = BTreeMap::new();
    let mapped: Vec<Json> = rows
        .iter()
        .map(|(mapping, other, path)| {
            let entry = entities.entry(mapping.entity.clone()).or_default();
            entry.0 += 1;
            entry.1.insert(mapping.field.clone());
            let name = super::file_ref(path).rsplit('/').next().unwrap_or_default().to_string();
            json!({
                "entity": mapping.entity, "field": mapping.field, "artifact": mapping.artifact,
                "from": mapping.from, "label": mapping.label, "element": mapping.element, "kind": mapping.kind,
                "kindText": if mapping.kind == "outline" { "Screen Outline" } else { "System Interface" },
                "title": mapping.title, "name": name, "component": other.component, "rootId": other.root_id,
                "path": other.relative(path), "line": mapping.line,
                "exists": match states.get(&mapping.artifact) {
                    Some(FieldState::There) => Some(true),
                    Some(FieldState::Broken) => Some(false),
                    _ => None,
                },
                "state": states.get(&mapping.artifact).map(|state| state.as_str()),
                "stateText": states.get(&mapping.artifact)
                    .map(|state| state_text(*state, &mapping.artifact)).unwrap_or_default(),
            })
        })
        .collect();
    let entity_rows: Vec<Json> = entities
        .into_iter()
        .map(|(entity, (count, fields))| json!({"entity": entity, "mappingCount": count, "fieldCount": fields.len()}))
        .collect();
    let mut out = Parameters::new();
    header(&context, &set, &mut out);
    out.insert("entity".into(), Value::string(&asked));
    out.insert("mappings".into(), json_value(&mapped));
    out.insert("entities".into(), json_value(&entity_rows));
    out.insert("truncated".into(), Value::Bool(truncated));
    Ok(out)
}

#[cfg(test)]
#[path = "mapping_tests.rs"]
mod tests;
