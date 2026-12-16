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

//! The files Java kept in its database: the `dbresource://` tree, each file's bytes, and its versions. A path keeps its
//! place, so a location another set imports opens. A directory the target has already is taken as the same one.

use std::collections::{BTreeMap, BTreeSet};

use moqui_core::{
    entity::{EntityFacade, WriteSwitches},
    resource::{
        blob::BlobStore,
        version::{with_version_author, VersionAuthor},
    },
    transaction::TransactionAttribute,
};
use moqui_lib::{
    error::Error,
    object::{Value, ValueMap},
};

use super::{
    encode,
    overlap::Installed,
    shared::{camel, field, java_id, primary, table, text, Pages},
    Journal, Mapper, Mapping, Outcome, SnapshotSource,
};

const NODE: &str = "db_resource";
const FILE: &str = "db_resource_file";
const VERSION: &str = "db_resource_file_history";
const NODES: &str = "moqui.resource.DbResource";

pub(super) fn prepare(facade: &EntityFacade) -> (Vec<Mapping>, impl Mapper + '_) {
    let mappings = [
        (
            NODES,
            table(
                NODE,
                "resource_id",
                "parent_resource_id filename is_file last_updated_stamp",
            ),
        ),
        (
            "moqui.resource.DbResourceFile",
            table(
                FILE,
                "resource_id",
                "mime_type version_name root_version_name file_data last_updated_stamp",
            ),
        ),
        (
            "moqui.resource.DbResourceFileHistory",
            table(
                VERSION,
                "resource_id version_name",
                "previous_version_name version_date user_id is_diff file_data last_updated_stamp",
            ),
        ),
    ]
    .map(|(entity, table)| primary(entity, table));
    (
        mappings.into(),
        Files {
            facade,
            tree: Tree::default(),
            places: BTreeMap::new(),
        },
    )
}

struct Node {
    parent: Option<String>,
    name: String,
    file: bool,
}

/// The source's `dbresource://` tree, its names only.
#[derive(Default)]
pub(super) struct Tree {
    nodes: BTreeMap<String, Node>,
    /// The nodes under each, the older first as Java finds them; under `None` the first segments.
    children: BTreeMap<Option<String>, Vec<String>>,
}

/// Sequenced ids in the order they were given: a shorter one is older.
fn by_age(id: &str) -> (usize, &str) {
    (id.len(), id)
}

impl Tree {
    pub(super) fn read(source: &mut dyn SnapshotSource, limit: usize) -> Result<Self, Error> {
        let wanted = table(NODE, "resource_id", "parent_resource_id filename is_file");
        let wanted = source.table("public", &wanted.name, &wanted.columns, &wanted.key)?;
        let mut tree = Self::default();
        let mut pages = Pages::new(&wanted, limit);
        while let Some(page) = pages.next(source)? {
            for row in page {
                let id = text(&row, "resource_id").to_string();
                let parent = field(&row, "parent_resource_id")
                    .filter(|parent| !parent.is_empty())
                    .map(String::from);
                tree.children.entry(parent.clone()).or_default().push(id.clone());
                tree.nodes.insert(
                    id,
                    Node {
                        parent,
                        name: text(&row, "filename").into(),
                        file: text(&row, "is_file").eq_ignore_ascii_case("Y"),
                    },
                );
            }
        }
        for children in tree.children.values_mut() {
            children.sort_by(|a, b| by_age(a).cmp(&by_age(b)));
        }
        Ok(tree)
    }

    /// The source id of the file at a `dbresource://` location.
    pub(super) fn file_at(&self, location: &str) -> Option<&str> {
        let path = location.strip_prefix("dbresource:")?;
        let mut at: Option<String> = None;
        for name in path.split('/').filter(|name| !name.is_empty()) {
            let under = self.children.get(&at)?;
            at = Some(under.iter().find(|id| self.nodes[*id].name == name)?.clone());
        }
        let (id, node) = self.nodes.get_key_value(&at?)?;
        node.file.then_some(id)
    }
}

/// Where a source node goes.
enum Place {
    /// The target's own node of that path.
    Held(String),
    Made(String),
    /// It cannot be imported, and neither can what is under it.
    Refused(&'static str),
    /// Under a node that is not imported, named here.
    Under(String),
}

impl Place {
    fn id(&self) -> Option<&str> {
        match self {
            Self::Held(id) | Self::Made(id) => Some(id),
            Self::Refused(_) | Self::Under(_) => None,
        }
    }
}

/// The bytes of a file of the target at a `dbresource://` location, `None` when there is none there.
pub(super) fn bytes_at(facade: &EntityFacade, location: &str) -> Result<Option<Vec<u8>>, Error> {
    facade.read_db_resource_bytes(location)
}

/// Put a new file at a `dbresource://` location of the target, without the rules, the log and the feeds of an ordinary
/// write, as the rows of an import are written. Its node and its bytes are one transaction: a node alone would be an
/// empty file to the next run, and not this one.
pub(super) fn write_at(
    facade: &EntityFacade,
    location: &str,
    bytes: &[u8],
    author: VersionAuthor,
) -> Result<(), Error> {
    let _import = WriteSwitches {
        disable_entity_eca: true,
        disable_audit_log: true,
        disable_data_feed: true,
        ..Default::default()
    }
    .enter();
    facade
        .transactions_for(NODES)?
        .run(TransactionAttribute::ForceNew, None, || {
            with_version_author(Some(author), || facade.write_db_resource(location, bytes))
        })
}

struct Files<'a> {
    facade: &'a EntityFacade,
    tree: Tree,
    places: BTreeMap<String, Place>,
}

/// Whether a name is one step of a path: `.` and `..` would be another directory to whoever resolves the path, and a
/// separator more than one step.
fn is_name(name: &str) -> bool {
    !name.trim().is_empty()
        && !matches!(name, "." | "..")
        && !name.contains(|c: char| matches!(c, '/' | '\\') || c.is_control())
}

/// A source node's id in the target. The two databases number theirs alike, so the old id can be another node's.
fn node_id(source: &str) -> Result<String, Error> {
    let key = encode(&[Value::string(source)])?;
    Ok(java_id("DR", &[NODE, &key]).as_str().unwrap_or_default().into())
}

/// The target's nodes by parent and name, each with whether it is a file.
type Held = BTreeMap<(Option<String>, String), (String, bool)>;

impl Files<'_> {
    /// The target's own nodes, without those an earlier run of this set made.
    fn held(&self) -> Result<Held, Error> {
        let made: BTreeSet<_> = self.tree.nodes.keys().map(|id| node_id(id)).collect::<Result<_, _>>()?;
        let mut held = Held::new();
        let fields = ["resourceId", "parentResourceId", "filename", "isFile"].map(String::from);
        self.facade.rows(NODES, &fields, None, &mut |row| {
            let id = text(&row, "resourceId").to_string();
            if made.contains(&id) {
                return Ok(());
            }
            let file = text(&row, "isFile").eq_ignore_ascii_case("Y");
            let parent = field(&row, "parentResourceId").map(String::from);
            let path = (parent, text(&row, "filename").to_string());
            if held.get(&path).is_none_or(|(other, _)| by_age(&id) < by_age(other)) {
                held.insert(path, (id, file));
            }
            Ok(())
        })?;
        Ok(held)
    }

    /// Place each node from the first segments down, so a node knows where its parent went.
    fn place(&mut self) -> Result<(), Error> {
        let held = self.held()?;
        let mut places: BTreeMap<String, Place> = BTreeMap::new();
        let mut waiting: Vec<Option<String>> = vec![None];
        while let Some(parent) = waiting.pop() {
            let into = parent
                .as_ref()
                .and_then(|id| places.get(id))
                .and_then(Place::id)
                .map(String::from);
            let mut names = BTreeSet::new();
            for id in self.tree.children.get(&parent).into_iter().flatten() {
                let node = &self.tree.nodes[id];
                let place = match &parent {
                    Some(parent) if into.is_none() => Place::Under(parent.clone()),
                    Some(parent) if self.tree.nodes[parent].file => Place::Refused("file-used-as-directory"),
                    _ if !is_name(&node.name) => Place::Refused("invalid-file-name"),
                    _ if !names.insert(node.name.as_str()) => Place::Refused("duplicate-path"),
                    _ => match held.get(&(into.clone(), node.name.clone())) {
                        None => Place::Made(node_id(id)?),
                        Some((_, file)) if *file != node.file => Place::Refused("path-taken"),
                        Some((held, _)) => Place::Held(held.clone()),
                    },
                };
                places.insert(id.clone(), place);
                waiting.push(Some(id.clone()));
            }
        }
        self.places = places;
        Ok(())
    }

    /// Keep bytes as the target does: in the row, or as a content blob over the size it keeps in one.
    fn keep(&self, row: &mut ValueMap, bytes: &[u8]) -> Result<(), Error> {
        let (name, value) = if bytes.len() as u64 > self.facade.db_resource_blob_threshold() {
            let info = BlobStore::new(self.facade.clone()).put_bytes(bytes)?;
            ("blobId", Value::string(info.id))
        } else {
            ("fileData", Value::Bytes(bytes.to_vec()))
        };
        row.insert(name.into(), value);
        Ok(())
    }

    fn node(&self, source: &ValueMap) -> Outcome {
        let resource = text(source, "resource_id");
        let id = match self.places.get(resource) {
            // its parents end nowhere, or in a circle
            None => return Outcome::Failed("no-path-to-file"),
            Some(Place::Refused(reason)) => return Outcome::Failed(reason),
            Some(Place::Under(parent)) => {
                return Outcome::Blocked {
                    mapping: NODE.into(),
                    key: vec![Value::string(parent)],
                }
            }
            Some(Place::Held(id)) => return Outcome::Reconciled(vec![Value::string(id)]),
            Some(Place::Made(id)) => Value::string(id),
        };
        let parent = self.tree.nodes[resource].parent.as_ref();
        let parent = parent.and_then(|parent| self.places.get(parent)).and_then(Place::id);
        let row = [
            ("resourceId", id.clone()),
            ("parentResourceId", parent.map_or(Value::Null, Value::string)),
            ("filename", source["filename"].clone()),
            ("isFile", source["is_file"].clone()),
            ("lastUpdatedStamp", source["last_updated_stamp"].clone()),
        ]
        .map(|(name, value)| (name.to_string(), value))
        .into_iter()
        .collect();
        Outcome::Write { key: vec![id], row }
    }
}

impl Mapper for Files<'_> {
    /// A file's bytes are read with its row and have no bound, so those rows are read one at a time.
    fn page_limit(&self, m: &Mapping, limit: usize) -> usize {
        if m.name == NODE {
            limit
        } else {
            1
        }
    }

    fn preflight(
        &mut self,
        _: &[Mapping],
        source: &mut dyn SnapshotSource,
        _: &mut Journal,
        limit: usize,
    ) -> Result<(), Error> {
        self.tree = Tree::read(source, limit)?;
        self.place()
    }

    fn project(
        &mut self,
        m: &Mapping,
        source: &ValueMap,
        _: Option<&[Value]>,
        journal: &Journal,
    ) -> Result<Outcome, Error> {
        if m.name == NODE {
            return Ok(self.node(source));
        }
        let source_key = m.table.key(source)?;
        let resource = text(source, "resource_id");
        let parent = if m.name == FILE { NODE } else { FILE };
        let Some(mut key) = journal.resolve(parent, &source_key[..1])? else {
            return Ok(Outcome::Blocked {
                mapping: parent.into(),
                key: source_key[..1].to_vec(),
            });
        };
        if !self.tree.nodes.get(resource).is_some_and(|node| node.file) {
            return Ok(Outcome::Failed("file-data-on-directory"));
        }
        let bytes = match &source["file_data"] {
            Value::Bytes(bytes) => Some(bytes.as_slice()),
            Value::Null => None,
            _ => return Ok(Outcome::Failed("invalid-file-data")),
        };
        if matches!(self.places.get(resource), Some(Place::Held(_))) {
            if m.name == VERSION {
                return Ok(Outcome::Excluded("installed-file-keeps-its-versions"));
            }
            let held = self
                .facade
                .db_resource_file_bytes(key[0].as_str().unwrap_or_default())?;
            return Ok(if held == bytes.unwrap_or_default() {
                Outcome::Reconciled(key)
            } else {
                Outcome::Failed("installed-file-differs")
            });
        }
        let mut row: ValueMap = source
            .iter()
            .filter(|(name, _)| *name != "file_data")
            .map(|(name, value)| (camel(name), value.clone()))
            .collect();
        row.insert("resourceId".into(), key[0].clone());
        if m.name == FILE {
            let size = i64::try_from(bytes.map_or(0, <[u8]>::len)).unwrap_or(i64::MAX);
            row.insert("fileSize".into(), Value::I64(size));
        } else {
            // Java never wrote a version as a difference and answers nothing for one
            if text(source, "is_diff").eq_ignore_ascii_case("Y") {
                return Ok(Outcome::Failed("review-difference-version"));
            }
            key.push(source_key[1].clone());
        }
        if let Some(bytes) = bytes {
            self.keep(&mut row, bytes)?;
        }
        Ok(Outcome::Write { key, row })
    }
}
