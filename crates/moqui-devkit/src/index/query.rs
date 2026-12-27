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
//! (plans/archive/Dev-HEMP.md §3.5, "Rules of the walk"): the reference type filter, which every reference list takes
//! so a much-used artifact's HEMP links are not cut off by a row limit, and the exact lookup, which names an artifact
//! by its id only and offers candidates for anything else, never the nearest match in its place.

use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde::Serialize;

use super::{artifact_of, describe, ensure, find, ArtifactRow, MemoryIndex, ARTIFACT, IN_CHUNK};
use crate::hemp::{registry, Reference};
use moqui_core::entity::fence;

/// Whether a reference of the type `ref_type` is of `filter`: every type when the filter is empty, the types it starts
/// when it ends in `-` (`hemp-` is every HEMP type), else that one type.
#[must_use]
pub fn type_matches(filter: &str, ref_type: &str) -> bool {
    let filter = filter.trim();
    filter.is_empty() || ref_type == filter || (filter.ends_with('-') && ref_type.starts_with(filter))
}

/// Why `filter` is no type filter: it holds a character no reference type has and a `LIKE` pattern reads (`%`, `_`,
/// `\`); `None` when it is one.
#[must_use]
pub fn type_filter_problem(filter: &str) -> Option<String> {
    filter
        .contains(['%', '_', '\\'])
        .then(|| format!("{filter} is not a reference type or a prefix ending in - (hemp-): no type has %, _ or \\"))
}

/// The condition on `refType` of the rows for a type filter ([`type_matches`]), or `None` for every type. A filter with
/// a pattern character ([`type_filter_problem`]) is compared whole, so it matches nothing.
pub(super) fn type_condition(filter: &str) -> Option<Condition> {
    let filter = filter.trim();
    if filter.is_empty() {
        None
    } else if filter.ends_with('-') && type_filter_problem(filter).is_none() {
        Some(Condition::like("refType", Value::string(format!("{filter}%"))))
    } else {
        Some(Condition::equals("refType", Value::string(filter)))
    }
}

/// The ids a name spells exactly, in the order they are tried: the name itself as an id; a `component://` location's
/// screen, or for a Rust, `.qvue` or JavaScript file its tagged file (`file:<location>`); and a HEMP reference with its
/// component (`my-site:story/FulfilOrder#a7k2`, plans/archive/Dev-HEMP.md §3.1) behind each kind it may be, an item of
/// its file's kind or the file.
#[must_use]
pub fn exact_ids(name: &str) -> Vec<String> {
    let name = name.trim();
    if name.is_empty() {
        return Vec::new();
    }
    let mut ids = vec![name.to_string()];
    if name.starts_with(crate::index::hemp::CRATE_SCHEME) {
        ids.push(format!("{}:{name}", crate::index::hemp::FILE_KIND));
        return ids;
    }
    if name.starts_with("component://") {
        if [".rs", ".qvue", ".js"]
            .iter()
            .any(|extension| name.ends_with(extension))
        {
            ids.push(format!("{}:{name}", crate::index::hemp::FILE_KIND));
        } else {
            ids.push(format!("screen:{name}"));
        }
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

/// The file of a `component://<component>/<path>` location in a component `factory` loaded, or of a
/// `crate://<crate>/src/<path>` one in the framework's checkout, when it is there.
#[must_use]
pub fn location_file(factory: &ExecutionContextFactory, location: &str) -> Option<std::path::PathBuf> {
    if let Some(path) = location.trim().strip_prefix(super::hemp::CRATE_SCHEME) {
        super::hemp::code_location("", location)?;
        return super::crates_dir(factory)
            .map(|crates| crates.join(path))
            .filter(|path| path.is_file());
    }
    let (name, rest) = location.trim().strip_prefix("component://")?.split_once('/')?;
    if rest.split('/').any(|part| part == "..") {
        return None;
    }
    factory
        .components()
        .iter()
        .find(|component| component.name == name)
        .map(|component| component.location.join(rest))
        .filter(|path| path.is_file())
}

/// The artifacts whose parent is one of `ids` in the rows, in a query for each few hundred of them.
///
/// # Errors
///
/// Returns an error when the index is not kept here or cannot be read.
pub fn children_of_ids(factory: &Arc<ExecutionContextFactory>, ids: &[&str]) -> Result<Vec<ArtifactRow>, Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    ensure(factory)?;
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let _lifted = fence::lift();
    let mut found = Vec::new();
    for chunk in ids.chunks(IN_CHUNK) {
        found.extend(
            facade
                .find(ARTIFACT)?
                .disable_authz()
                .condition(Condition::is_in(
                    "parentArtifactId",
                    chunk.iter().map(|id| Value::string(*id)).collect(),
                ))
                .order_by("filePath", false)
                .order_by("sequenceNum", false)
                .list()?
                .values()
                .iter()
                .map(artifact_of),
        );
    }
    Ok(found)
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

/// Up to `limit` artifacts of `kinds` in the rows whose short name is `short`, in one bounded query.
///
/// # Errors
///
/// Returns an error when the index is not kept here or cannot be read.
pub fn with_short_name(
    factory: &Arc<ExecutionContextFactory>,
    kinds: &[&str],
    short: &str,
    limit: usize,
) -> Result<Vec<ArtifactRow>, Error> {
    ensure(factory)?;
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let _lifted = fence::lift();
    Ok(facade
        .find(ARTIFACT)?
        .disable_authz()
        .condition(Condition::is_in(
            "artifactKind",
            kinds.iter().map(|kind| Value::string(*kind)).collect(),
        ))
        .eq("shortName", Value::string(short))
        .order_by("devArtifactId", false)
        .limit(i64::try_from(limit).unwrap_or(i64::MAX))
        .list()?
        .values()
        .iter()
        .map(artifact_of)
        .collect())
}

/// Whether an artifact's id in the rows starts with `prefix` (`entity:mantle.order.`), in one query of one row. A `%`
/// or `_` in the prefix matches as `LIKE` reads it, so the answer may be yes for a near prefix, never no for a present
/// one.
///
/// # Errors
///
/// Returns an error when the index is not kept here or cannot be read.
pub fn has_id_prefix(factory: &Arc<ExecutionContextFactory>, prefix: &str) -> Result<bool, Error> {
    ensure(factory)?;
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let _lifted = fence::lift();
    Ok(!facade
        .find(ARTIFACT)?
        .disable_authz()
        .select_field("devArtifactId")
        .condition(Condition::like("devArtifactId", Value::string(format!("{prefix}%"))))
        .limit(1)
        .list()?
        .values()
        .is_empty())
}

/// Every artifact the file `path` defines in the rows, its items in theirs too, in file order (`in_file` keeps the
/// top-level ones).
///
/// # Errors
///
/// Returns an error when the index is not kept here or cannot be read.
pub fn of_file(factory: &Arc<ExecutionContextFactory>, path: &str) -> Result<Vec<ArtifactRow>, Error> {
    ensure(factory)?;
    let facade = factory.entity().ok_or_else(|| Error::new("no entity facade"))?;
    let _lifted = fence::lift();
    let path = super::canonical(std::path::Path::new(path)).display().to_string();
    Ok(facade
        .find(ARTIFACT)?
        .disable_authz()
        .eq("filePath", Value::string(path))
        .order_by("sequenceNum", false)
        .list()?
        .values()
        .iter()
        .map(artifact_of)
        .collect())
}

#[cfg(test)]
#[path = "query_tests.rs"]
mod tests;
