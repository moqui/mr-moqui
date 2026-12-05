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

//! What a reference query and a lookup share over the memory index, the rows and another project's index
//! (plans/Dev-HEMP.md §3.5, "Rules of the walk"): the reference type filter, which every reference list takes so a
//! much-used artifact's HEMP links are not cut off by a row limit, and the exact lookup, which names an artifact by its
//! id only and offers candidates for anything else, never the nearest match in its place.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde::Serialize;

use super::{describe, find, ArtifactRow, MemoryIndex};
use crate::hemp::{registry, Reference};

/// Whether a reference of the type `ref_type` is of `filter`: every type when the filter is empty, the types it starts
/// when it ends in `-` (`hemp-` is every HEMP type), else that one type.
#[must_use]
pub fn type_matches(filter: &str, ref_type: &str) -> bool {
    let filter = filter.trim();
    filter.is_empty() || ref_type == filter || (filter.ends_with('-') && ref_type.starts_with(filter))
}

/// The condition on `refType` of the rows for a type filter ([`type_matches`]), or `None` for every type.
pub(super) fn type_condition(filter: &str) -> Option<Condition> {
    let filter = filter.trim();
    if filter.is_empty() {
        None
    } else if filter.ends_with('-') {
        // `_` and `%` are in no reference type
        Some(Condition::like("refType", Value::string(format!("{filter}%"))))
    } else {
        Some(Condition::equals("refType", Value::string(filter)))
    }
}

/// The ids a name spells exactly, in the order they are tried: the name itself as an id; a `component://` screen
/// location's screen; and a HEMP reference with its component (`my-site:story/FulfilOrder#a7k2`, plans/Dev-HEMP.md
/// §3.1) behind each kind it may be, an item of its file's kind or the file.
#[must_use]
pub fn exact_ids(name: &str) -> Vec<String> {
    let name = name.trim();
    if name.is_empty() {
        return Vec::new();
    }
    let mut ids = vec![name.to_string()];
    if name.starts_with("component://") {
        ids.push(format!("screen:{name}"));
        return ids;
    }
    let Some(reference) = Reference::parse(name).filter(|reference| {
        reference.component.is_some() && !reference.path.contains(':') && name.split(':').count() == 2
    }) else {
        return ids;
    };
    let file = registry::file_of_path(&format!("{}.xml", reference.path))
        .or_else(|| registry::file_of_path(&format!("{}.excalidraw", reference.path)));
    if let Some(file) = file {
        match &reference.id {
            None => ids.push(format!("{}:{reference}", file.kind)),
            Some(_) => ids.extend(
                registry::ITEMS
                    .iter()
                    .filter(|item| item.root == file.root)
                    .map(|item| format!("{}:{reference}", item.kind)),
            ),
        }
    }
    ids
}

/// What an exact lookup found: the artifact, or for a name no artifact has as its id, the candidates to offer.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase", tag = "found")]
pub enum Lookup {
    #[serde(rename = "artifact")]
    Found { artifact: Box<ArtifactRow> },
    #[serde(rename = "none")]
    Missing { candidates: Vec<ArtifactRow> },
}

impl Lookup {
    /// The artifact found, when one was.
    #[must_use]
    pub fn artifact(self) -> Option<ArtifactRow> {
        match self {
            Self::Found { artifact } => Some(*artifact),
            Self::Missing { .. } => None,
        }
    }
}

/// The candidates a lookup offers.
const CANDIDATES: usize = 10;

impl MemoryIndex {
    /// The artifact `name` spells exactly ([`exact_ids`]), with no fallback to a match of its name.
    #[must_use]
    pub fn exact(&self, name: &str) -> Option<ArtifactRow> {
        exact_ids(name).iter().find_map(|id| self.describe(id))
    }

    /// [`Self::exact`], or the best matches of the name to offer in its place.
    #[must_use]
    pub fn lookup(&self, name: &str) -> Lookup {
        match self.exact(name) {
            Some(artifact) => Lookup::Found {
                artifact: Box::new(artifact),
            },
            None => Lookup::Missing {
                candidates: self.find(name, &[], CANDIDATES),
            },
        }
    }
}

/// The artifact `name` spells exactly in the rows ([`exact_ids`]), with no fallback to a match of its name.
///
/// # Errors
///
/// Returns an error when the index is not kept here or cannot be read.
pub fn exact(factory: &Arc<ExecutionContextFactory>, name: &str) -> Result<Option<ArtifactRow>, Error> {
    for id in exact_ids(name) {
        if let Some(found) = describe(factory, &id)? {
            return Ok(Some(found));
        }
    }
    Ok(None)
}

/// [`exact`], or the best matches of the name in the rows to offer in its place.
///
/// # Errors
///
/// Returns an error when the index is not kept here or cannot be read.
pub fn lookup(factory: &Arc<ExecutionContextFactory>, name: &str) -> Result<Lookup, Error> {
    Ok(match exact(factory, name)? {
        Some(artifact) => Lookup::Found {
            artifact: Box::new(artifact),
        },
        None => Lookup::Missing {
            candidates: find(factory, name, &[], &[], CANDIDATES)?,
        },
    })
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
