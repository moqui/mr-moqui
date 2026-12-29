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

//! "Designed by" on the entity, service and screen editors (plans/archive/Dev-HEMP.md §3.5, §6): the design items that
//! name an implementation artifact or one of its descendants (a screen's forms and their fields), from the artifact
//! index in a few bounded queries: the descendants level by level, then the HEMP links to them (`hemp-implements`,
//! `hemp-prototype`, `hemp-maps` and the rest, written in the design's file) and the tags in them (`hemp-tag`, written in
//! the implementation file), each design item once with how it names the artifact and the Artifact Browser's url on it
//! for its Trace.

use std::collections::{BTreeMap, HashSet};

use moqui_core::context::{Error, ExecutionContext};
use moqui_core::native::{NativeRegistry, Parameters, ServiceInfo};
use moqui_devkit::autodoc::source::{DbSource, DocIndex};
use moqui_devkit::index::{self, Direction, RefEntry};
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use serde_json::{json, Value as Json};

use crate::tier::Tier;
use crate::workspace::{json_value, text, Context};

pub(crate) fn register(registry: &mut NativeRegistry) -> Result<(), Error> {
    registry.service_function(moqui_core::service_location!(get_designed_by), get_designed_by)
}

/// The most design items listed.
pub(crate) const LIMIT: usize = 50;

/// What a reference type says of the design item, for a list ("prototype", "tag").
fn how(ref_type: &str) -> String {
    ref_type
        .strip_prefix(moqui_devkit::hemp::REF_TYPE_PREFIX)
        .unwrap_or(ref_type)
        .to_string()
}

/// A design item of the index (`outline-element:my-site:outline/Pack#e3m9`) as its kind and its reference
/// (`my-site:outline/Pack#e3m9`).
fn split_id(id: &str) -> (&str, &str) {
    id.split_once(':').unwrap_or(("", id))
}

/// One design item naming the artifact: its index id and how, each way it names it once.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Designer {
    pub id: String,
    pub how: Vec<String>,
}

/// The design items of `incoming` (the HEMP links to the artifact, their `from` the design item) and `tags` (the tags in
/// it, their target the design item), each once, by id, at most `limit`; and whether some were left out.
pub(crate) fn designers(incoming: &[RefEntry], tags: &[RefEntry], limit: usize) -> (Vec<Designer>, bool) {
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let entries = incoming
        .iter()
        .filter(|entry| entry.ref_type != index::hemp::TAG_REF_TYPE)
        .map(|entry| (entry.from.clone(), how(&entry.ref_type)))
        .chain(
            tags.iter()
                .filter(|entry| entry.ref_type == index::hemp::TAG_REF_TYPE)
                .filter_map(|entry| entry.to_id.clone().map(|id| (id, how(&entry.ref_type)))),
        );
    for (id, how) in entries {
        if id.is_empty() {
            continue;
        }
        let ways = found.entry(id).or_default();
        if !ways.contains(&how) {
            ways.push(how);
        }
    }
    let truncated = found.len() > limit;
    let list = found
        .into_iter()
        .take(limit)
        .map(|(id, how)| Designer { id, how })
        .collect();
    (list, truncated)
}

/// How deep the walk goes below the artifact: a screen, its forms, their fields, a field's parameters.
const DEPTH: usize = 4;

/// The most artifacts the walk asks about, the artifact and its descendants.
const MOST_IDS: usize = 2000;

/// `artifact` and its descendants, level by level (a screen, its forms and transitions, a form's fields), at most
/// [`DEPTH`] levels and [`MOST_IDS`] ids, each level one question of `source`.
fn with_descendants(source: &dyn DocIndex, artifact: &str) -> Result<Vec<String>, moqui_lib::error::Error> {
    let mut all = vec![artifact.to_string()];
    let mut seen: HashSet<String> = all.iter().cloned().collect();
    let mut level = all.clone();
    for _ in 0..DEPTH {
        if level.is_empty() || all.len() >= MOST_IDS {
            break;
        }
        let ids: Vec<&str> = level.iter().map(String::as_str).collect();
        let mut next = Vec::new();
        for row in source.children_of_ids(&ids)? {
            if all.len() >= MOST_IDS {
                break;
            }
            if seen.insert(row.id.clone()) {
                all.push(row.id.clone());
                next.push(row.id);
            }
        }
        level = next;
    }
    Ok(all)
}

/// The design items that name `artifact` or a descendant of it in `source`: the `hemp-` links to them and their tags,
/// as [`designers`] gives them.
///
/// # Errors
///
/// Returns an error when the index cannot be read.
pub(crate) fn designers_of(
    source: &dyn DocIndex,
    artifact: &str,
    limit: usize,
) -> Result<(Vec<Designer>, bool), moqui_lib::error::Error> {
    let all = with_descendants(source, artifact)?;
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let incoming = source.refs_of_type_ids(&ids, Direction::In, moqui_devkit::hemp::REF_TYPE_PREFIX)?;
    let tags = source.refs_of_type_ids(&ids, Direction::Out, index::hemp::TAG_REF_TYPE)?;
    Ok(designers(&incoming, &tags, limit))
}

/// A design item with its artifact, when the source describes it.
pub(crate) type DesignerRow = (Designer, Option<index::ArtifactRow>);

/// [`designers_of`] with each design item's artifact as the references' other side gives it (the rows fill it in; none
/// for one the source does not describe), for the Artifact Browser's Designed by group.
///
/// # Errors
///
/// Returns an error when the index cannot be read.
pub(crate) fn designer_rows(
    source: &dyn DocIndex,
    artifact: &str,
    limit: usize,
) -> Result<(Vec<DesignerRow>, bool), moqui_lib::error::Error> {
    let all = with_descendants(source, artifact)?;
    let ids: Vec<&str> = all.iter().map(String::as_str).collect();
    let incoming = source.refs_of_type_ids(&ids, Direction::In, moqui_devkit::hemp::REF_TYPE_PREFIX)?;
    let tags = source.refs_of_type_ids(&ids, Direction::Out, index::hemp::TAG_REF_TYPE)?;
    let (list, truncated) = designers(&incoming, &tags, limit);
    let mut rows: std::collections::HashMap<String, index::ArtifactRow> = std::collections::HashMap::new();
    for row in incoming.iter().chain(&tags).filter_map(|entry| entry.other.clone()) {
        rows.entry(row.id.clone()).or_insert(row);
    }
    let found = list
        .into_iter()
        .map(|designer| {
            let row = rows.get(&designer.id).cloned();
            (designer, row)
        })
        .collect();
    Ok((found, truncated))
}

// hemp: dev-aide:outline/DesignedBy
/// `get#HempDesignedBy`: the design items that name `artifact` (an index id: `entity:...`, `service:...`,
/// `screen:component://...`) or one of its parts (a screen's forms and transitions, an entity's fields), each with its
/// reference, its kind, how it names it (prototype, implements, maps, tag, ...) and the Artifact Browser's url on it;
/// at most 50, `truncated` when there are more. Empty, with `indexed` false, while the index is not built.
fn get_designed_by(
    ec: &ExecutionContext,
    _service: &ServiceInfo<'_>,
    parameters: &Parameters,
) -> Result<Parameters, LibError> {
    let context = Context::of(ec, Tier::View)?;
    let artifact = text(parameters, "artifact").trim().to_string();
    let mut out = Parameters::new();
    let built = !artifact.is_empty() && index::is_built(&context.factory);
    out.insert("indexed".into(), Value::Bool(built));
    if !built {
        out.insert("designers".into(), Value::List(Vec::new()));
        out.insert("truncated".into(), Value::Bool(false));
        return Ok(out);
    }
    let source = DbSource::new(std::sync::Arc::clone(&context.factory));
    let (list, truncated) = designers_of(&source, &artifact, LIMIT).map_err(|err| LibError::new(err.to_string()))?;
    let rows: Vec<Json> = list
        .iter()
        .map(|designer| {
            let (kind, reference) = split_id(&designer.id);
            json!({
                "id": designer.id, "kind": kind, "reference": reference, "how": designer.how.join(", "),
                "traceUrl": format!("/qapps/dev/Artifacts/Browse?artifactId={}", super::query_value(&designer.id)),
            })
        })
        .collect();
    out.insert("designers".into(), json_value(&rows));
    out.insert("truncated".into(), Value::Bool(truncated));
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(ref_type: &str, from: &str, to_id: Option<&str>) -> RefEntry {
        RefEntry {
            path: String::new(),
            line: 0,
            column: 0,
            ref_type: ref_type.to_string(),
            from: from.to_string(),
            to_kind: String::new(),
            to_name: String::new(),
            to_id: to_id.map(str::to_string),
            resolved: true,
            other: None,
            calls: 0,
            observed_only: false,
            operation: String::new(),
            origin: String::new(),
            origin_hash: String::new(),
            pin: None,
        }
    }

    #[test]
    fn a_design_item_is_listed_once_with_each_way_it_names_the_artifact() {
        let screen = "screen:component://site/screen/Site/Pack.xml";
        let incoming = vec![
            entry("hemp-prototype", "outline:site:outline/Pack", Some(screen)),
            entry("hemp-implements", "outline-element:site:outline/Pack#e1abc", None),
        ];
        let tags = vec![
            entry("hemp-tag", screen, Some("outline:site:outline/Pack")),
            entry("hemp-tag", "form:x", Some("outline-element:site:outline/Pack#e1abc")),
        ];
        let (list, truncated) = designers(&incoming, &tags, 50);
        assert!(!truncated);
        assert_eq!(
            list,
            vec![
                Designer {
                    id: "outline-element:site:outline/Pack#e1abc".into(),
                    how: vec!["implements".into(), "tag".into()]
                },
                Designer {
                    id: "outline:site:outline/Pack".into(),
                    how: vec!["prototype".into(), "tag".into()]
                },
            ]
        );
        let (list, truncated) = designers(&incoming, &tags, 1);
        assert!(truncated);
        assert_eq!(list.len(), 1);
        assert_eq!(split_id(&list[0].id), ("outline-element", "site:outline/Pack#e1abc"));
    }

    /// An index of a screen, its form and the form's field, the field tagged for an outline element and mapped by an
    /// outline field: what a source answers, as the rows and the memory index do.
    struct Index {
        children: Vec<(&'static str, &'static str)>,
        refs: Vec<(RefEntry, &'static str, Direction)>,
    }

    fn row(id: &str, parent: &str) -> moqui_devkit::index::ArtifactRow {
        moqui_devkit::index::ArtifactRow {
            id: id.to_string(),
            kind: id.split(':').next().unwrap_or_default().to_string(),
            name: id.to_string(),
            short_name: id.to_string(),
            component: "site".into(),
            path: String::new(),
            line: 0,
            column: 0,
            summary: String::new(),
            parent: Some(parent.to_string()),
            origin: String::new(),
            marks: String::new(),
        }
    }

    impl DocIndex for Index {
        fn describe(&self, _id: &str) -> Result<Option<moqui_devkit::index::ArtifactRow>, moqui_lib::error::Error> {
            Ok(None)
        }
        fn artifacts(&self, _kinds: &[&str]) -> Result<Vec<moqui_devkit::index::ArtifactRow>, moqui_lib::error::Error> {
            Ok(Vec::new())
        }
        fn children(&self, id: &str) -> Result<Vec<moqui_devkit::index::ArtifactRow>, moqui_lib::error::Error> {
            Ok(self
                .children
                .iter()
                .filter(|(_, parent)| *parent == id)
                .map(|(child, parent)| row(child, parent))
                .collect())
        }
        fn refs(&self, id: &str, direction: Direction) -> Result<Vec<RefEntry>, moqui_lib::error::Error> {
            Ok(self
                .refs
                .iter()
                .filter(|(_, at, way)| *at == id && *way == direction)
                .map(|(entry, _, _)| entry.clone())
                .collect())
        }
        fn loaded(&self, _name: &str) -> bool {
            true
        }
        fn stamp(&self) -> String {
            String::new()
        }
    }

    #[test]
    fn a_tag_or_link_on_a_grandchild_of_the_artifact_names_it() {
        let screen = "screen:component://site/screen/Site/Pack.xml";
        let form = "form:component://site/screen/Site/Pack.xml#PackForm";
        let field = "form-field:component://site/screen/Site/Pack.xml#PackForm@quantity";
        let index = Index {
            children: vec![(form, screen), (field, form)],
            refs: vec![
                (
                    entry("hemp-tag", field, Some("outline-element:site:outline/Pack#e1abc")),
                    field,
                    Direction::Out,
                ),
                (
                    entry("hemp-maps", "outline-field:site:outline/Pack#f1abc", Some(field)),
                    field,
                    Direction::In,
                ),
                (
                    entry("hemp-designs", "outline-element:site:outline/Other#e2abc", Some(screen)),
                    screen,
                    Direction::Out,
                ),
            ],
        };
        let (list, truncated) = designers_of(&index, screen, 50).unwrap();
        assert!(!truncated);
        assert_eq!(
            list,
            vec![
                Designer {
                    id: "outline-element:site:outline/Pack#e1abc".into(),
                    how: vec!["tag".into()]
                },
                Designer {
                    id: "outline-field:site:outline/Pack#f1abc".into(),
                    how: vec!["maps".into()]
                },
            ]
        );
        assert_eq!(with_descendants(&index, screen).unwrap(), vec![screen, form, field]);
    }
}
