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

//! The artifact index the docs are read from (plans/archive/Autodoc.md, "Generator"): a memory index (an export and
//! `moqui autodoc`: the files as they are, references read from them) or a dev server's rows (the Dev AIDE's viewer: one
//! doc at a time, with the calls observed at run time). The HEMP trace reads the same ([`crate::hemp::trace`]), so a
//! project's memory index answers it too.

use std::collections::HashSet;
use std::sync::Arc;

use moqui_core::context::ExecutionContextFactory;
use moqui_lib::error::Error;

use crate::index::{self, ArtifactRow, Direction, MemoryIndex, RefEntry, RefTable};

/// What the docs and the HEMP trace read of an index.
pub trait DocIndex {
    /// The artifact `id`.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn describe(&self, id: &str) -> Result<Option<ArtifactRow>, Error>;

    /// Every artifact of `kinds`.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn artifacts(&self, kinds: &[&str]) -> Result<Vec<ArtifactRow>, Error>;

    /// The artifacts whose parent is `id`, in file order.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn children(&self, id: &str) -> Result<Vec<ArtifactRow>, Error>;

    /// The artifacts whose parent is one of `ids`; a source that reads a database does it in a few queries.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn children_of_ids(&self, ids: &[&str]) -> Result<Vec<ArtifactRow>, Error> {
        let mut found = Vec::new();
        for id in ids {
            found.extend(self.children(id)?);
        }
        Ok(found)
    }

    /// What uses `id` (`In`) or what it uses (`Out`); an entity's or screen's parts count as it.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn refs(&self, id: &str, direction: Direction) -> Result<Vec<RefEntry>, Error>;

    /// [`DocIndex::refs`] of each of `ids`, one after another; a source that reads a database does it in a few queries.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn refs_of_ids(&self, ids: &[&str], direction: Direction) -> Result<Vec<RefEntry>, Error> {
        let mut entries = Vec::new();
        for id in ids {
            entries.extend(self.refs(id, direction)?);
        }
        Ok(entries)
    }

    /// [`DocIndex::refs`] of the reference types `ref_type` ([`index::type_matches`]); a source that reads a database
    /// filters in the query.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn refs_of_type(&self, id: &str, direction: Direction, ref_type: &str) -> Result<Vec<RefEntry>, Error> {
        let mut entries = self.refs(id, direction)?;
        entries.retain(|entry| index::type_matches(ref_type, &entry.ref_type));
        Ok(entries)
    }

    /// [`DocIndex::refs_of_type`] of each of `ids`.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn refs_of_type_ids(&self, ids: &[&str], direction: Direction, ref_type: &str) -> Result<Vec<RefEntry>, Error> {
        let mut entries = Vec::new();
        for id in ids {
            entries.extend(self.refs_of_type(id, direction, ref_type)?);
        }
        Ok(entries)
    }

    /// Whether the component `name` is loaded, so a reference into it that does not resolve is broken rather than not
    /// verifiable.
    fn loaded(&self, name: &str) -> bool;

    /// What identifies the files read: the same files give the same stamp.
    fn stamp(&self) -> String;

    /// Up to `limit` artifacts of `kinds` whose short name is `short` (where a HEMP link's target may have moved); a
    /// source that reads a database asks for no more.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn with_short_name(&self, kinds: &[&str], short: &str, limit: usize) -> Result<Vec<ArtifactRow>, Error> {
        let mut found = self.artifacts(kinds)?;
        found.retain(|artifact| artifact.short_name == short);
        found.truncate(limit);
        Ok(found)
    }

    /// Whether any artifact's id starts with `prefix` (`entity:mantle.order.`: whether a package is loaded,
    /// [`crate::hemp::owner`]); a source that reads a database asks for one row.
    ///
    /// # Errors
    ///
    /// Returns an error when the index cannot be read.
    fn has_id_prefix(&self, prefix: &str) -> Result<bool, Error> {
        let kind = prefix.split(':').next().unwrap_or_default();
        Ok(self
            .artifacts(&[kind])?
            .iter()
            .any(|artifact| artifact.id.starts_with(prefix)))
    }
}

/// A memory index with its reference table.
pub struct MemorySource<'a> {
    index: &'a MemoryIndex,
    table: RefTable<'a>,
    /// The components the artifacts are in.
    components: HashSet<&'a str>,
}

impl<'a> MemorySource<'a> {
    #[must_use]
    pub fn new(index: &'a MemoryIndex) -> Self {
        Self {
            index,
            table: index.ref_table(),
            components: index
                .artifacts
                .iter()
                .map(|artifact| artifact.component.as_str())
                .collect(),
        }
    }
}

impl DocIndex for MemorySource<'_> {
    fn artifacts(&self, kinds: &[&str]) -> Result<Vec<ArtifactRow>, Error> {
        Ok(self
            .index
            .artifacts
            .iter()
            .filter(|artifact| kinds.contains(&artifact.kind.as_str()))
            .cloned()
            .collect())
    }

    fn children(&self, id: &str) -> Result<Vec<ArtifactRow>, Error> {
        Ok(self.table.children(id))
    }

    fn describe(&self, id: &str) -> Result<Option<ArtifactRow>, Error> {
        Ok(self.index.describe(id))
    }

    fn refs(&self, id: &str, direction: Direction) -> Result<Vec<RefEntry>, Error> {
        Ok(self.table.refs(id, direction))
    }

    fn refs_of_type(&self, id: &str, direction: Direction, ref_type: &str) -> Result<Vec<RefEntry>, Error> {
        Ok(self.table.refs_of_type(id, direction, ref_type))
    }

    fn loaded(&self, name: &str) -> bool {
        self.components.contains(name)
    }

    fn stamp(&self) -> String {
        self.index.stamp().hash
    }

    fn with_short_name(&self, kinds: &[&str], short: &str, limit: usize) -> Result<Vec<ArtifactRow>, Error> {
        Ok(self
            .index
            .artifacts
            .iter()
            .filter(|artifact| artifact.short_name == short && kinds.contains(&artifact.kind.as_str()))
            .take(limit)
            .cloned()
            .collect())
    }

    fn has_id_prefix(&self, prefix: &str) -> Result<bool, Error> {
        Ok(self
            .index
            .artifacts
            .iter()
            .any(|artifact| artifact.id.starts_with(prefix)))
    }
}

/// The rows of a dev server's index.
pub struct DbSource {
    factory: Arc<ExecutionContextFactory>,
}

impl DbSource {
    #[must_use]
    pub fn new(factory: Arc<ExecutionContextFactory>) -> Self {
        Self { factory }
    }
}

impl DocIndex for DbSource {
    fn artifacts(&self, kinds: &[&str]) -> Result<Vec<ArtifactRow>, Error> {
        let kinds: Vec<String> = kinds.iter().map(|kind| (*kind).to_string()).collect();
        index::of_kinds(&self.factory, &kinds, &[], usize::MAX)
    }

    fn children(&self, id: &str) -> Result<Vec<ArtifactRow>, Error> {
        index::children(&self.factory, id)
    }

    fn refs(&self, id: &str, direction: Direction) -> Result<Vec<RefEntry>, Error> {
        index::refs(&self.factory, id, direction, &[])
    }

    fn refs_of_ids(&self, ids: &[&str], direction: Direction) -> Result<Vec<RefEntry>, Error> {
        index::refs_of_ids(&self.factory, ids, direction, &[])
    }

    fn describe(&self, id: &str) -> Result<Option<ArtifactRow>, Error> {
        index::describe(&self.factory, id)
    }

    fn children_of_ids(&self, ids: &[&str]) -> Result<Vec<ArtifactRow>, Error> {
        index::children_of_ids(&self.factory, ids)
    }

    fn refs_of_type(&self, id: &str, direction: Direction, ref_type: &str) -> Result<Vec<RefEntry>, Error> {
        index::refs_typed(&self.factory, id, direction, &[], ref_type)
    }

    fn refs_of_type_ids(&self, ids: &[&str], direction: Direction, ref_type: &str) -> Result<Vec<RefEntry>, Error> {
        index::refs_of_ids_typed(&self.factory, ids, direction, &[], ref_type)
    }

    fn loaded(&self, name: &str) -> bool {
        self.factory.components().iter().any(|component| component.name == name)
    }

    fn stamp(&self) -> String {
        index::stamp(&self.factory).map(|stamp| stamp.hash).unwrap_or_default()
    }

    fn with_short_name(&self, kinds: &[&str], short: &str, limit: usize) -> Result<Vec<ArtifactRow>, Error> {
        index::with_short_name(&self.factory, kinds, short, limit)
    }

    fn has_id_prefix(&self, prefix: &str) -> Result<bool, Error> {
        index::has_id_prefix(&self.factory, prefix)
    }
}
