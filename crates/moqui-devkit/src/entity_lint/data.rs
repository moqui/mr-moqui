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

//! Data records have attributes and nested relationships that are not ordinary field references in the index.

use std::collections::BTreeMap;

use moqui_core::context::ExecutionContextFactory;
use moqui_db::model::{EntityDefinition, EntityModel};
use moqui_lib::error::Error;
use moqui_lib::node::MNode;

use super::Report;
use crate::{index::component_files, ArtifactKind};

pub(super) fn check(factory: &ExecutionContextFactory, model: &EntityModel, report: &mut Report) -> Result<(), Error> {
    let mut errors = Vec::new();
    for file in component_files(factory) {
        if !matches!(file.kind, ArtifactKind::Entity | ArtifactKind::Data)
            || file.path.extension().is_none_or(|ext| ext != "xml")
        {
            continue;
        }
        let document = std::fs::read_to_string(&file.path)
            .map_err(|err| Error::new(format!("{}: {err}", file.location)))
            .and_then(|text| MNode::parse_shared(&file.location, &text));
        let root = match document {
            Ok(document) => document,
            Err(err) => {
                errors.push(err.to_string());
                continue;
            }
        };
        let mut counts = BTreeMap::new();
        let mut findings = Vec::new();
        let mut note = |target: String| {
            let number = counts.entry(target.clone()).or_insert(0usize);
            *number += 1;
            report.errors.insert(format!(
                "deprecated-reference {target} from {} data #{number}",
                file.location
            ));
        };
        if file.kind == ArtifactKind::Entity {
            for entity in root.child_iter() {
                for seed in entity.named_iter("seed-data") {
                    for node in seed.child_iter() {
                        if !record(&node, model, None, &mut note) && node.name().contains('.') {
                            findings.push(format!("unknown-seed-entity {} from {}", node.name(), file.location));
                        }
                    }
                }
            }
        } else {
            for node in root.child_iter() {
                record(&node, model, None, &mut note);
            }
        }
        report.errors.extend(findings);
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(Error::new(errors.join("\n")))
    }
}

pub(super) fn record(
    node: &MNode,
    model: &EntityModel,
    parent: Option<&EntityDefinition>,
    note: &mut impl FnMut(String),
) -> bool {
    let tag = node.name();
    let name = tag.rsplit(':').next().unwrap_or(&tag).replace('-', "#");
    let target = parent
        .and_then(|e| e.relationship(&name))
        .map_or(name.as_str(), |r| &r.related);
    let Ok(entity) = model.entity(target) else { return false };
    if entity.deprecated {
        note(format!("entity:{}", entity.full_name));
    }
    for field in entity.fields.iter().filter(|field| field.deprecated) {
        if node.attribute(&field.name).is_some() || node.named_iter(&field.name).next().is_some() {
            note(format!("field:{}.{}", entity.full_name, field.name));
        }
    }
    for child in node.child_iter() {
        if entity.field(&child.name()).is_none() {
            record(&child, model, Some(entity), note);
        }
    }
    true
}
