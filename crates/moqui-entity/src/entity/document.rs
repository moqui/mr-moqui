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

//! Data documents, a port of `EntityDataDocument`.
//!
//! A `DataDocument` names a primary entity and field paths (`Rel:Rel:field`). One query joins the
//! primary entity to every relationship on those paths (outer joins), then rows merge into one
//! nested map per primary key. A type-one relationship is flattened into its parent. A type-many
//! relationship is a list of maps under the relationship's document alias. Expression fields
//! (paths that start with `(`) run after the query with the document map as their names.
//!
//! Each document carries the control fields `_type` (the document id), `_id` (primary key values
//! joined with `::`), `_timestamp`, `_index` (lower-case `indexName`), and `_entity`.

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use indexmap::IndexMap;
use jiff::Timestamp;
use moqui_db::json_field::{self, JsonKey};
use moqui_db::model::FieldAlias;
use moqui_db::sql::{Condition, FieldRef, LimitOffset, OrderBy};
use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use moqui_lib::object::{to_plain_string, Value};

use super::facade::EntityFacade;
use super::query_rest::{each_code_view_row, CodeView};

const PRIMARY_ALIAS: &str = "PRIM";
const DOCUMENT: &str = "moqui.entity.document.DataDocument";
const DOCUMENT_FIELD: &str = "moqui.entity.document.DataDocumentField";
const DOCUMENT_REL_ALIAS: &str = "moqui.entity.document.DataDocumentRelAlias";
const DOCUMENT_CONDITION: &str = "moqui.entity.document.DataDocumentCondition";

/// A document as a nested map, control fields first.
pub type Document = moqui_lib::object::ValueMap;

/// One `DataDocument` definition, resolved against the entity model.
#[derive(Clone, Debug)]
pub struct DocumentInfo {
    pub data_document_id: String,
    /// Lower-case `indexName`, when set.
    pub index_name: Option<String>,
    pub primary_entity: String,
    /// Short alias or full name of the primary entity, the `_entity` control field.
    pub primary_entity_label: String,
    pub primary_pk: Vec<String>,
    /// Java's `hasAllPrimaryPks`: each primary key field is a field alias of the document, so the rows of one
    /// primary record merge into one document. Otherwise each row is a document.
    pub has_all_primary_pks: bool,
    pub manual_data_service: Option<String>,
    pub manual_mapping_service: Option<String>,
    pub root: FieldNode,
    pub conditions: Vec<DocCondition>,
    pub has_expression: bool,
    /// The fields left out because they are encrypted or a password field (SEC-DAT-02), as `alias (entity)`: a
    /// caller that must refuse such a document, a business dataset, reads them here.
    pub omitted: Vec<String>,
}

/// Fields of one entity in the tree, and the relationships below it.
#[derive(Clone, Debug)]
pub struct FieldNode {
    /// Full name of the entity this node reads.
    pub entity: String,
    /// Member alias in the document query.
    pub member_alias: String,
    pub fields: Vec<DocField>,
    pub relationships: Vec<RelNode>,
    /// Whether it reads the audit log of one field that is no custom field, as an order's changes of status.
    pub audits_column: bool,
}

#[derive(Clone, Debug)]
pub struct DocField {
    /// Entity field name, or the expression text for an expression field.
    pub path_element: String,
    /// Name in the document.
    pub alias: String,
    /// `DataDocumentField.fieldType`: a search mapping type such as `keyword` or `double`.
    pub field_type: Option<String>,
    /// Dictionary type of the entity field. `None` for an expression.
    pub entity_type: Option<String>,
    pub sortable: bool,
    pub function: Option<String>,
    pub is_expression: bool,
    /// `searchRole`: title, subtitle, code, category, or quality.
    pub search_role: Option<String>,
    /// `searchWeight`: A, B, C, or D.
    pub search_weight: Option<String>,
    /// `defaultDisplay`: `Y` or `N`, else `None`; the `default-display` of its alias in the document's view.
    pub default_display: Option<bool>,
}

#[derive(Clone, Debug)]
pub struct RelNode {
    pub relationship: String,
    /// Key in the parent map for a type-many relationship.
    pub document_alias: String,
    pub type_one: bool,
    pub node: FieldNode,
}

#[derive(Clone, Debug)]
pub struct DocCondition {
    pub field_alias: String,
    pub operator: String,
    pub field_value: Option<String>,
    pub to_field_alias: Option<String>,
    pub post_query: bool,
}

#[derive(Default)]
struct InfoCache {
    /// The feed definition generation the infos were read at. See [`super::cache::feed_definition_generation`].
    generation: u64,
    infos: HashMap<String, Arc<DocumentInfo>>,
}

impl DocumentInfo {
    /// The document id for a query row, from the primary key aliases. Without every primary key field aliased it is,
    /// as Java's `makeDocId`, made of the document's fields of those names, each empty when there is none, so a
    /// one-field key gives no `_id`.
    fn doc_id(&self, row: &BTreeMap<String, Value>) -> String {
        self.primary_pk
            .iter()
            .map(|name| {
                let alias = if self.has_all_primary_pks {
                    pk_alias(name)
                } else {
                    name.clone()
                };
                row.get(&alias).map(id_part_text).unwrap_or_default()
            })
            .collect::<Vec<_>>()
            .join("::")
    }

    /// Every field node with the relationship path that reaches it.
    pub fn walk(&self, mut visit: impl FnMut(&[&RelNode], &FieldNode)) {
        fn step<'a>(path: &mut Vec<&'a RelNode>, node: &'a FieldNode, visit: &mut dyn FnMut(&[&RelNode], &FieldNode)) {
            visit(path, node);
            for rel in &node.relationships {
                path.push(rel);
                step(path, &rel.node, visit);
                path.pop();
            }
        }
        let mut path = Vec::new();
        step(&mut path, &self.root, &mut visit);
    }
}

/// Load and cache a document definition. A write to a `moqui.entity.document` entity, or
/// [`clear_document_cache`], drops the cache.
///
/// # Errors
///
/// Returns an error when the document, its primary entity, a relationship, or a field is not
/// defined.
pub fn document_info(facade: &EntityFacade, data_document_id: &str) -> Result<Arc<DocumentInfo>, Error> {
    let generation = super::cache::feed_definition_generation(facade);
    let found = facade.with_slot(InfoCache::default, |cache| {
        if cache.generation != generation {
            cache.infos.clear();
            cache.generation = generation;
        }
        cache.infos.get(data_document_id).cloned()
    });
    if let Some(found) = found {
        return Ok(found);
    }
    let info = Arc::new(load_info(facade, data_document_id)?);
    facade.with_slot(InfoCache::default, |cache| {
        if cache.generation == generation {
            cache.infos.insert(data_document_id.to_string(), Arc::clone(&info));
        }
    });
    Ok(info)
}

/// Forget cached document definitions, after a `DataDocument` record changes.
pub fn clear_document_cache(facade: &EntityFacade) {
    facade.with_slot(InfoCache::default, |cache| cache.infos.clear());
}

/// Document ids whose `indexName` is `index_name`, case-insensitive.
///
/// # Errors
///
/// Returns an error when the `DataDocument` table cannot be read.
pub fn documents_in_index(facade: &EntityFacade, index_name: &str) -> Result<Vec<String>, Error> {
    let wanted = index_name.to_ascii_lowercase();
    let rows = facade.find(DOCUMENT)?.order_by("dataDocumentId", false).list()?;
    Ok(rows
        .iter()
        .filter(|row| text(row.get("indexName")).is_some_and(|name| name.to_ascii_lowercase() == wanted))
        .filter_map(|row| text(row.get("dataDocumentId")))
        .collect())
}

/// The ids of the documents that have an `indexName`, in order: every document type the search store may hold.
///
/// # Errors
///
/// Returns an error when the `DataDocument` table cannot be read.
pub fn indexed_documents(facade: &EntityFacade) -> Result<Vec<String>, Error> {
    let rows = facade.find(DOCUMENT)?.order_by("dataDocumentId", false).list()?;
    Ok(rows
        .iter()
        .filter(|row| text(row.get("indexName")).is_some_and(|name| !name.trim().is_empty()))
        .filter_map(|row| text(row.get("dataDocumentId")))
        .collect())
}

/// `getDataDocuments`. `condition` names document field aliases. `from` and `thru` keep documents
/// where any member's `lastUpdatedStamp` is in `[from, thru)` or null.
///
/// # Errors
///
/// Returns an error when the definition is bad or the query fails.
pub fn data_documents(
    facade: &EntityFacade,
    data_document_id: &str,
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
) -> Result<Vec<Document>, Error> {
    let info = document_info(facade, data_document_id)?;
    let stamp = thru.unwrap_or_else(Timestamp::now);
    let docs = query_documents(facade, &info, condition, from, thru, stamp)?;
    post_process(facade, &info, docs)
}

/// Java's `writeDocumentsToWriter`: the documents of each id as JSON, comma separated, with a newline after the last,
/// pretty printed (four spaces) when asked. Returns the text and how many documents it holds.
///
/// # Errors
///
/// Returns an error when a definition is bad or a query fails.
pub fn documents_json(
    facade: &EntityFacade,
    data_document_ids: &[String],
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
    pretty: bool,
) -> Result<(String, usize), Error> {
    json_of(facade, data_document_ids, condition, from, thru, pretty, false)
}

/// [`documents_json`] for the user in place: of the rows of each document's view, those a find of theirs reads, under the
/// entity filters of the artifact running it.
///
/// # Errors
///
/// As [`documents_json`]; also when the user may not view a document's view.
pub fn user_documents_json(
    facade: &EntityFacade,
    data_document_ids: &[String],
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
    pretty: bool,
) -> Result<(String, usize), Error> {
    json_of(facade, data_document_ids, condition, from, thru, pretty, true)
}

/// `condition` with the entity filters of a find of the document's view, whose members have the entity aliases of the
/// document's query.
fn user_condition(facade: &EntityFacade, id: &str, condition: Option<Condition>) -> Result<Option<Condition>, Error> {
    let view = format!("DataDocument.{id}");
    let _artifact = super::value::EntityArtifact::push(facade, &view, "view", "list")?;
    Ok((crate::hooks::get().entity_filters)(&view, condition))
}

fn json_of(
    facade: &EntityFacade,
    data_document_ids: &[String],
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
    pretty: bool,
    for_user: bool,
) -> Result<(String, usize), Error> {
    let mut out = String::new();
    let mut written = 0_usize;
    for id in data_document_ids {
        let condition = if for_user {
            user_condition(facade, id, condition.clone())?
        } else {
            condition.clone()
        };
        for document in data_documents(facade, id, condition, from, thru)? {
            if written > 0 {
                out.push_str(",\n");
            }
            let json = moqui_lib::json::to_json(&Value::Map(document));
            if pretty {
                let mut bytes = Vec::new();
                let formatter = serde_json::ser::PrettyFormatter::with_indent(b"    ");
                let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, formatter);
                serde::Serialize::serialize(&json, &mut serializer)
                    .map_err(|err| Error::new("could not write a document as JSON").with_source(err))?;
                out.push_str(&String::from_utf8_lossy(&bytes));
            } else {
                out.push_str(&json.to_string());
            }
            written += 1;
        }
    }
    if written > 0 {
        out.push('\n');
    }
    Ok((out, written))
}

/// Java's `writeDocumentsToFile`: the documents in a JSON array in a new file. A file that is already there is a
/// message error and nothing is written. Returns how many documents were written.
///
/// # Errors
///
/// Returns an error when a query fails or the file cannot be written.
pub fn write_documents_to_file(
    facade: &EntityFacade,
    path: &std::path::Path,
    data_document_ids: &[String],
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
    pretty: bool,
) -> Result<usize, Error> {
    super::fence::check_effect(super::fence::Effect::Resource, &path.display().to_string())?;
    let file = match std::fs::OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
            message_error(format!("File {} already exists.", path.display()));
            return Ok(0);
        }
        Err(err) => return Err(Error::new(format!("could not create {}", path.display())).with_source(err)),
    };
    let written = write_array(facade, file, path, data_document_ids, condition, from, thru, pretty)?;
    message(format!("Wrote {written} documents to file {}", path.display()));
    Ok(written)
}

/// Java's `writeDocumentsToDirectory`: one file per document id, `{id}.json`, in the directory (made when missing). A
/// file already there is a message error and that document is skipped. Returns how many documents were written.
///
/// # Errors
///
/// Returns an error when a query fails or a file cannot be written.
pub fn write_documents_to_directory(
    facade: &EntityFacade,
    dir: &std::path::Path,
    data_document_ids: &[String],
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
    pretty: bool,
) -> Result<usize, Error> {
    super::fence::check_effect(super::fence::Effect::Resource, &dir.display().to_string())?;
    if !dir.exists() {
        std::fs::create_dir(dir)
            .map_err(|err| Error::new(format!("could not create {}", dir.display())).with_source(err))?;
    }
    if !dir.is_dir() {
        message_error(format!("Path {} is not a directory.", dir.display()));
        return Ok(0);
    }
    let mut written = 0;
    for id in data_document_ids {
        let path = dir.join(format!("{id}.json"));
        let file = match std::fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => file,
            Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => {
                message_error(format!(
                    "File {} already exists, skipping document {id}.",
                    path.display()
                ));
                continue;
            }
            Err(err) => return Err(Error::new(format!("could not create {}", path.display())).with_source(err)),
        };
        written += write_array(
            facade,
            file,
            &path,
            std::slice::from_ref(id),
            condition.clone(),
            from,
            thru,
            pretty,
        )?;
        message(format!("Wrote {written} records to file {}", path.display()));
    }
    Ok(written)
}

#[allow(clippy::too_many_arguments)]
fn write_array(
    facade: &EntityFacade,
    mut file: std::fs::File,
    path: &std::path::Path,
    data_document_ids: &[String],
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
    pretty: bool,
) -> Result<usize, Error> {
    use std::io::Write;
    let (text, written) = documents_json(facade, data_document_ids, condition, from, thru, pretty)?;
    // As Java, an empty object closes the list; here with the comma Java leaves out, so the file is valid JSON.
    let body = if written > 0 {
        format!("[\n{},\n{{}}\n]\n", text.trim_end())
    } else {
        "[\n{}\n]\n".to_string()
    };
    file.write_all(body.as_bytes())
        .map_err(|err| Error::new(format!("could not write {}", path.display())).with_source(err))?;
    Ok(written)
}

fn message(text: String) {
    (crate::hooks::get().add_message)(text);
}

fn message_error(text: String) {
    (crate::hooks::get().add_error)(text);
}

/// Documents for the given `_id` values. An id with no matching document is left out.
///
/// # Errors
///
/// Returns an error when the definition is bad or the query fails.
pub fn documents_by_ids(facade: &EntityFacade, data_document_id: &str, ids: &[String]) -> Result<Vec<Document>, Error> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    let info = document_info(facade, data_document_id)?;
    let types = pk_java_types(facade, &info.primary_entity, &info.primary_pk)?;
    let mut out = Vec::new();
    for chunk in ids.chunks(200) {
        let condition = ids_condition(&info, &types, chunk)?;
        out.extend(data_documents(facade, data_document_id, Some(condition), None, None)?);
    }
    Ok(out)
}

/// `feedDataDocuments`: read documents in primary-key order and hand them to `sink` in batches of
/// `batch_size`. `sink` returns false to stop. Returns how many documents were read.
///
/// # Errors
///
/// Returns an error when the definition is bad, a query fails, or `sink` fails.
pub fn feed_documents(
    facade: &EntityFacade,
    data_document_id: &str,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
    batch_size: usize,
    mut sink: impl FnMut(Vec<Document>) -> Result<bool, Error>,
) -> Result<usize, Error> {
    let info = document_info(facade, data_document_id)?;
    let types = pk_java_types(facade, &info.primary_entity, &info.primary_pk)?;
    let batch_size = batch_size.max(1);
    let stamp = thru.unwrap_or_else(Timestamp::now);
    let mut after: Option<Vec<Value>> = None;
    let mut count = 0usize;
    loop {
        // Page on the primary entity alone, so one document never splits across pages. Each page starts after the
        // last key of the one before, not at an offset, so a row written while the pages are read shifts nothing:
        // no row is read twice or skipped.
        let mut find = facade.find(&info.primary_entity)?;
        for name in &info.primary_pk {
            find = find.select_field(name).order_by(name, false);
        }
        if let Some(last) = &after {
            find = find.condition(after_key(&info.primary_pk, last));
        }
        let keys = find.limit(i64::try_from(batch_size).unwrap_or(i64::MAX)).list()?;
        let Some(last) = keys.iter().last() else {
            break;
        };
        after = Some(
            info.primary_pk
                .iter()
                .map(|name| last.get(name).cloned().unwrap_or(Value::Null))
                .collect(),
        );
        let ids: Vec<String> = keys
            .iter()
            .map(|value| {
                info.primary_pk
                    .iter()
                    .map(|name| value.get(name).map(id_part_text).unwrap_or_default())
                    .collect::<Vec<_>>()
                    .join("::")
            })
            .collect();
        let condition = ids_condition(&info, &types, &ids)?;
        let docs = query_documents(facade, &info, Some(condition), from, thru, stamp)?;
        let docs = post_process(facade, &info, docs)?;
        count += docs.len();
        if !docs.is_empty() && !sink(docs)? {
            break;
        }
        if keys.len() < batch_size {
            break;
        }
    }
    Ok(count)
}

/// Rows whose primary key sorts after `last` in the order the pages are read: `(a, b) > (la, lb)` written out as
/// `a > la OR (a = la AND b > lb)`.
fn after_key(names: &[String], last: &[Value]) -> Condition {
    let mut ors = Vec::with_capacity(names.len());
    for (at, (name, value)) in names.iter().zip(last).enumerate() {
        let mut ands: Vec<Condition> = names
            .iter()
            .zip(last)
            .take(at)
            .map(|(name, value)| Condition::equals(name.as_str(), value.clone()))
            .collect();
        ands.push(Condition::greater(name.as_str(), value.clone()));
        ors.push(Condition::and(ands));
    }
    Condition::or(ors)
}

/// The text of one primary key value in a document's `_id` and in a data feed's pending `primaryKey`:
/// [`to_plain_string`], so a timestamp, date or time is its epoch milliseconds. The two must be the same text, or the
/// feed's delivery takes a record it just assembled for one that is gone and calls the feed's delete service for it.
#[must_use]
pub fn id_part_text(value: &Value) -> String {
    to_plain_string(value)
}

/// One part of an id as the value of a primary key field of `java_type`: epoch milliseconds, or the ISO text of a
/// pending row queued before ids were millis, become the timestamp, date or time they name. A part that does not
/// convert stays text.
pub(crate) fn id_part_value(part: &str, java_type: &str) -> Value {
    let text = Value::string(part);
    crate::hooks::convert_checked(&text, java_type).unwrap_or(text)
}

/// The Java type of each of `names`, fields of `entity_name`; empty for a field with no dictionary type.
pub(crate) fn pk_java_types(facade: &EntityFacade, entity_name: &str, names: &[String]) -> Result<Vec<String>, Error> {
    facade.with_entity(entity_name, |entity, _, model| {
        Ok(names
            .iter()
            .map(|name| {
                entity
                    .fields
                    .iter()
                    .find(|field| &field.name == name)
                    .and_then(|field| model.dictionary_type(&field.field_type))
                    .map(|dictionary| dictionary.java_type.clone())
                    .unwrap_or_default()
            })
            .collect())
    })
}

/// `id` in the text a document's `_id` has: each part read as its primary key field's type and written again with
/// [`id_part_text`], so a pending row queued with a timestamp's ISO text names the same record as its document. An id
/// that does not fit the document (no definition, the wrong number of parts) is given back as it is.
#[must_use]
pub fn canonical_id(facade: &EntityFacade, data_document_id: &str, id: &str) -> String {
    let Ok(info) = document_info(facade, data_document_id) else {
        return id.to_string();
    };
    let Ok(types) = pk_java_types(facade, &info.primary_entity, &info.primary_pk) else {
        return id.to_string();
    };
    let parts: Vec<&str> = if types.len() == 1 {
        vec![id]
    } else {
        id.split("::").collect()
    };
    if parts.len() != types.len() {
        return id.to_string();
    }
    parts
        .iter()
        .zip(&types)
        .map(|(part, java_type)| id_part_text(&id_part_value(part, java_type)))
        .collect::<Vec<_>>()
        .join("::")
}

fn ids_condition(info: &DocumentInfo, types: &[String], ids: &[String]) -> Result<Condition, Error> {
    if let ([pk], [java_type]) = (info.primary_pk.as_slice(), types) {
        let values = ids.iter().map(|id| id_part_value(id, java_type)).collect();
        return Ok(Condition::is_in(FieldRef::new(pk_alias(pk)), values));
    }
    let mut ors = Vec::with_capacity(ids.len());
    for id in ids {
        let parts: Vec<&str> = id.split("::").collect();
        if parts.len() != info.primary_pk.len() {
            return Err(Error::new(format!(
                "document id {id} does not have {} key values for {}",
                info.primary_pk.len(),
                info.data_document_id
            )));
        }
        let ands = info
            .primary_pk
            .iter()
            .zip(types)
            .zip(parts)
            .map(|((name, java_type), part)| {
                Condition::equals(FieldRef::new(pk_alias(name)), id_part_value(part, java_type))
            })
            .collect();
        ors.push(Condition::and(ands));
    }
    Ok(Condition::or(ors))
}

fn pk_alias(name: &str) -> String {
    format!("_pk_{name}")
}

fn load_info(facade: &EntityFacade, data_document_id: &str) -> Result<DocumentInfo, Error> {
    let document = facade
        .find(DOCUMENT)?
        .eq("dataDocumentId", Value::string(data_document_id))
        .one()?
        .ok_or_else(|| Error::new(format!("No DataDocument found with ID {data_document_id}")))?;
    let mut field_rows: Vec<_> = facade
        .find(DOCUMENT_FIELD)?
        .eq("dataDocumentId", Value::string(data_document_id))
        .list()?
        .values()
        .to_vec();
    field_rows.sort_by_key(|row| {
        let seq = text(row.get("fieldSeqId")).unwrap_or_default();
        let number = match row.get("sequenceNum") {
            Some(Value::I32(number)) => i64::from(*number),
            Some(Value::I64(number)) => *number,
            _ => seq.parse::<i64>().unwrap_or(i64::MAX),
        };
        (number, text(row.get("fieldPath")).unwrap_or_default())
    });
    let mut rel_aliases = HashMap::new();
    for row in facade
        .find(DOCUMENT_REL_ALIAS)?
        .eq("dataDocumentId", Value::string(data_document_id))
        .list()?
        .iter()
    {
        if let (Some(name), Some(alias)) = (text(row.get("relationshipName")), text(row.get("documentAlias"))) {
            rel_aliases.insert(name, alias);
        }
    }
    let mut conditions = Vec::new();
    for row in facade
        .find(DOCUMENT_CONDITION)?
        .eq("dataDocumentId", Value::string(data_document_id))
        .order_by("conditionSeqId", false)
        .list()?
        .iter()
    {
        let Some(field_alias) = text(row.get("fieldNameAlias")) else {
            continue;
        };
        conditions.push(DocCondition {
            field_alias,
            operator: text(row.get("operator")).unwrap_or_else(|| "equals".to_string()),
            field_value: text(row.get("fieldValue")),
            to_field_alias: text(row.get("toFieldNameAlias")),
            post_query: text(row.get("postQuery")).as_deref() == Some("Y"),
        });
    }

    let primary_name = text(document.get("primaryEntityName"))
        .ok_or_else(|| Error::new(format!("DataDocument {data_document_id} has no primaryEntityName")))?;
    let (primary_entity, primary_label, primary_pk) = facade.with_entity(&primary_name, |entity, _, _| {
        Ok((
            entity.full_name.clone(),
            entity.short_alias.clone().unwrap_or_else(|| entity.full_name.clone()),
            entity
                .pk_field_names()
                .into_iter()
                .map(str::to_string)
                .collect::<Vec<_>>(),
        ))
    })?;
    let mut root = FieldNode {
        entity: primary_entity.clone(),
        member_alias: PRIMARY_ALIAS.to_string(),
        fields: Vec::new(),
        relationships: Vec::new(),
        audits_column: false,
    };
    let mut member_count = 0usize;
    let mut has_expression = false;
    let mut omitted = Vec::new();
    for row in &field_rows {
        let Some(path) = text(row.get("fieldPath")) else {
            continue;
        };
        let elements = field_path_to_list(&path);
        let Some((last, rels)) = elements.split_last() else {
            continue;
        };
        let mut node = &mut root;
        for rel_name in rels {
            node = child_node(
                facade,
                node,
                rel_name,
                &rel_aliases,
                &mut member_count,
                data_document_id,
            )?;
        }
        let is_expression = last.starts_with('(');
        let alias = text(row.get("fieldNameAlias")).unwrap_or_else(|| last_name(last).to_string());
        if is_expression && text(row.get("fieldNameAlias")).is_none() {
            return Err(Error::new(format!(
                "DataDocument {data_document_id} expression field {path} needs a fieldNameAlias"
            )));
        }
        let entity_type = if is_expression {
            None
        } else {
            let entity_name = node.entity.clone();
            let (field_type, encrypted) = facade.with_entity(&entity_name, |entity, _, _| {
                if let Some(key) = entity.json_key(last)? {
                    return Ok((key.type_name().to_string(), false));
                }
                entity
                    .field(last)
                    .map(|field| (field.field_type.clone(), field.encrypt))
                    .ok_or_else(|| {
                        Error::new(format!(
                            "Could not find field [{last}] for entity [{entity_name}] in DataDocument [{data_document_id}]"
                        ))
                    })
            })?;
            // a custom field limited to groups is not put in a document, as every reader of the document sees all of it
            if !node.audits_column && super::custom_fields::is_limited(facade, &entity_name, last)? {
                omitted.push(format!("{alias} ({entity_name})"));
                tracing::warn!(
                    "DataDocument {data_document_id} field {path} is a custom field limited to groups and is left out of the \
                     document, which any reader of it would see"
                );
                continue;
            }
            // an encrypted field or a password field is not put in a document, whose rows are read with
            // authorization off, decrypted, and indexed (plans/archive/Security-Review-Medium.md SEC-DAT-02)
            if encrypted || super::sensitive::USER_ACCOUNT_SECRET_FIELDS.contains(&last.as_str()) {
                omitted.push(format!("{alias} ({entity_name})"));
                tracing::warn!(
                    "DataDocument {data_document_id} field {path} is encrypted or a password and is left out of the document"
                );
                continue;
            }
            Some(field_type)
        };
        let function = text(row.get("functionName"));
        if let Some(function) = function.as_deref() {
            super::derived::check_row_function(function)
                .map_err(|err| Error::new(format!("DataDocument {data_document_id} field {path}: {err}")))?;
        }
        has_expression |= is_expression;
        node.fields.push(DocField {
            path_element: last.clone(),
            alias,
            field_type: text(row.get("fieldType")),
            entity_type,
            sortable: text(row.get("sortable")).as_deref() == Some("Y"),
            function,
            is_expression,
            search_role: text(row.get("searchRole")),
            search_weight: text(row.get("searchWeight")),
            default_display: match text(row.get("defaultDisplay")).as_deref() {
                Some("Y") => Some(true),
                Some("N") => Some(false),
                _ => None,
            },
        });
    }
    let mut aliases = std::collections::HashSet::new();
    collect_aliases(&root, &mut aliases);
    let has_all_primary_pks = primary_pk.iter().all(|name| aliases.contains(name.as_str()));
    Ok(DocumentInfo {
        data_document_id: data_document_id.to_string(),
        index_name: text(document.get("indexName")).map(|name| name.to_ascii_lowercase()),
        primary_entity,
        primary_entity_label: primary_label,
        primary_pk,
        has_all_primary_pks,
        manual_data_service: text(document.get("manualDataServiceName")),
        manual_mapping_service: text(document.get("manualMappingServiceName")),
        root,
        conditions,
        has_expression,
        omitted,
    })
}

/// The field aliases of `node` and every node below it.
fn collect_aliases<'a>(node: &'a FieldNode, out: &mut std::collections::HashSet<&'a str>) {
    out.extend(node.fields.iter().map(|field| field.alias.as_str()));
    for rel in &node.relationships {
        collect_aliases(&rel.node, out);
    }
}

fn child_node<'a>(
    facade: &EntityFacade,
    node: &'a mut FieldNode,
    rel_name: &str,
    rel_aliases: &HashMap<String, String>,
    member_count: &mut usize,
    data_document_id: &str,
) -> Result<&'a mut FieldNode, Error> {
    if let Some(index) = node.relationships.iter().position(|rel| rel.relationship == rel_name) {
        return Ok(&mut node.relationships[index].node);
    }
    let parent = node.entity.clone();
    let (related, type_one, short_alias, key_values) = facade.with_entity(&parent, |entity, _, _| {
        let rel = entity.relationship(rel_name).ok_or_else(|| {
            Error::new(format!(
                "Could not find relationship [{rel_name}] for entity [{parent}] in DataDocument [{data_document_id}]"
            ))
        })?;
        Ok((
            rel.related.clone(),
            rel.relationship_type.starts_with("one"),
            rel.short_alias.clone(),
            rel.key_values.clone(),
        ))
    })?;
    let related = facade.with_entity(&related, |entity, _, _| Ok(entity.full_name.clone()))?;
    let document_alias = rel_aliases
        .get(rel_name)
        .cloned()
        .or(short_alias)
        .unwrap_or_else(|| rel_name.to_string());
    let member_alias = format!("MBR{member_count}");
    *member_count += 1;
    node.relationships.push(RelNode {
        relationship: rel_name.to_string(),
        document_alias,
        type_one,
        node: FieldNode {
            audits_column: super::custom_fields::audits_a_column(&related, &key_values),
            entity: related,
            member_alias,
            fields: Vec::new(),
            relationships: Vec::new(),
        },
    });
    let last = node.relationships.len() - 1;
    Ok(&mut node.relationships[last].node)
}

/// The name a document's field with no `fieldNameAlias` has, from its field path: the field, or of a key of a json field
/// the key, `weight` of `parts:customFields.weight:number-decimal`.
pub fn default_field_name(path: &str) -> String {
    field_path_to_list(path)
        .last()
        .map(|last| last_name(last).to_string())
        .unwrap_or_default()
}

/// [`default_field_name`] of the last part of a path.
fn last_name(last: &str) -> &str {
    match JsonKey::split(last) {
        Some((_, key)) if !last.starts_with('(') => key.split(':').next().unwrap_or(key),
        _ => last,
    }
}

/// `Rel:Rel:field`. An expression keeps its colons: `issuances:(a ? b : c)` is `issuances` and the
/// expression.
///
/// The last part may be a key of a json field with its type, `customFields.weight:number-decimal`.
pub fn field_path_to_list(path: &str) -> Vec<String> {
    match path.find('(') {
        None => {
            let mut out: Vec<String> = path.split(':').map(str::to_string).collect();
            // a relationship's name has no lower-case part after its last point
            let typed = |name: &String| JsonKey::split(name).is_some_and(|(_, key)| json_field::is_key(key));
            if out.len() > 1 && typed(&out[out.len() - 2]) {
                if let (Some(type_name), Some(key)) = (out.pop(), out.last_mut()) {
                    key.push(':');
                    key.push_str(&type_name);
                }
            }
            out
        }
        Some(0) => vec![path.to_string()],
        Some(open) => {
            let (relationships, expression) = path.split_at(open);
            let mut out: Vec<String> = relationships
                .trim_end_matches(':')
                .split(':')
                .map(str::to_string)
                .collect();
            out.push(expression.to_string());
            out
        }
    }
}

fn code_view(info: &DocumentInfo) -> CodeView {
    let mut relationships = Vec::new();
    let mut aliases = Vec::new();
    for name in &info.primary_pk {
        aliases.push(FieldAlias::column(pk_alias(name), PRIMARY_ALIAS, Some(name.clone())));
    }
    info.walk(|path, node| {
        if let Some(rel) = path.last() {
            let parent = if path.len() > 1 {
                path[path.len() - 2].node.member_alias.clone()
            } else {
                PRIMARY_ALIAS.to_string()
            };
            relationships.push((rel.node.member_alias.clone(), parent, rel.relationship.clone(), true));
        }
        for field in &node.fields {
            if field.is_expression {
                continue;
            }
            aliases.push(FieldAlias {
                function: field.function.clone(),
                ..FieldAlias::column(
                    field.alias.clone(),
                    node.member_alias.clone(),
                    Some(field.path_element.clone()),
                )
            });
        }
    });
    CodeView {
        name: format!("DataDocument.{}", info.data_document_id),
        primary_alias: PRIMARY_ALIAS.to_string(),
        primary_entity: info.primary_entity.clone(),
        relationships,
        aliases,
    }
}

/// The document's view as a `view-entity` element, as Java's `makeEntityDefinition` builds it: `DataDocument.{id}`, the
/// primary entity as `PRIM`, each relationship an optional member with its key maps and its key values as a condition,
/// each field an alias with its `functionName` and `defaultDisplay`, and an expression field a `pq-expression` alias.
/// The aliases come in the order of the field tree, each member's fields before the members below it. Unlike
/// [`code_view`] it has no primary key aliases of its own.
pub(crate) fn entity_view_node(facade: &EntityFacade, info: &DocumentInfo) -> Result<MNode, Error> {
    let node = MNode::new("view-entity");
    node.set_attribute("entity-name", info.data_document_id.clone());
    node.set_attribute("package", "DataDocument");
    let primary = node.append("member-entity");
    primary.set_attribute("entity-alias", PRIMARY_ALIAS);
    primary.set_attribute("entity-name", info.primary_entity.clone());
    let mut failed = None;
    info.walk(|path, field_node| {
        if failed.is_some() {
            return;
        }
        if let Some(rel) = path.last() {
            let parent = path.len().checked_sub(2).map_or(&info.root, |at| &path[at].node);
            if let Err(err) = append_relationship_member(facade, &node, parent, rel) {
                failed = Some(err);
                return;
            }
        }
        for field in &field_node.fields {
            let alias = node.append("alias");
            alias.set_attribute("name", field.alias.clone());
            if field.is_expression {
                alias.set_attribute("pq-expression", field.path_element.clone());
            } else {
                alias.set_attribute("entity-alias", field_node.member_alias.clone());
                alias.set_attribute("field", field.path_element.clone());
                if let Some(function) = &field.function {
                    alias.set_attribute("function", function.clone());
                }
            }
            if let Some(display) = field.default_display {
                alias.set_attribute("default-display", if display { "true" } else { "false" });
            }
        }
    });
    match failed {
        Some(err) => Err(err),
        None => Ok(node),
    }
}

/// Java's `addRelationshipMember`: the related entity joined optionally from `parent` by the relationship's keys, its
/// key values an `entity-condition` of the member.
fn append_relationship_member(
    facade: &EntityFacade,
    node: &MNode,
    parent: &FieldNode,
    rel: &RelNode,
) -> Result<(), Error> {
    let relationship = facade.with_entity(&parent.entity, |entity, _, _| {
        entity.relationship(&rel.relationship).cloned().ok_or_else(|| {
            Error::new(format!(
                "Relationship not found with name [{}] on entity [{}]",
                rel.relationship, parent.entity
            ))
        })
    })?;
    let member = node.append("member-entity");
    member.set_attribute("entity-alias", rel.node.member_alias.clone());
    member.set_attribute("entity-name", relationship.related.clone());
    member.set_attribute("join-from-alias", parent.member_alias.clone());
    member.set_attribute("join-optional", "true");
    for (field_name, related) in &relationship.key_pairs {
        let key_map = member.append("key-map");
        key_map.set_attribute("field-name", field_name.clone());
        key_map.set_attribute("related", related.clone());
    }
    if !relationship.key_values.is_empty() {
        let condition = member.append("entity-condition");
        for key_value in &relationship.key_values {
            let econdition = condition.append("econdition");
            econdition.set_attribute("entity-alias", rel.node.member_alias.clone());
            econdition.set_attribute("field-name", key_value.related.clone());
            econdition.set_attribute("value", key_value.value.clone());
        }
    }
    Ok(())
}

/// The documents of the view's rows, merged as the rows are read from a cursor ([`each_code_view_row`]), as Java's
/// `getDataDocuments` iterates them: the documents are held, the rows are not.
fn query_documents(
    facade: &EntityFacade,
    info: &DocumentInfo,
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
    stamp: Timestamp,
) -> Result<Vec<Document>, Error> {
    let (view, condition, order) = document_query(info, condition, from, thru)?;
    let _authz = (crate::hooks::get().disable_authz)();
    let mut merger = DocMerger::new(info, stamp);
    each_code_view_row(facade, &view, condition, order, LimitOffset::default(), &mut |row| {
        merger.add(&row);
        Ok(())
    })?;
    Ok(merger.finish())
}

/// The view of a document's query, its condition and its order (the primary entity's key).
fn document_query(
    info: &DocumentInfo,
    condition: Option<Condition>,
    from: Option<Timestamp>,
    thru: Option<Timestamp>,
) -> Result<(CodeView, Option<Condition>, Vec<OrderBy>), Error> {
    let view = code_view(info);
    let mut conditions = Vec::new();
    for cond in &info.conditions {
        if cond.post_query {
            continue;
        }
        conditions.push(document_condition(cond)?);
    }
    if from.is_some() || thru.is_some() {
        let mut members = vec![PRIMARY_ALIAS.to_string()];
        members.extend(view.relationships.iter().map(|(alias, ..)| alias.clone()));
        let mut ors = Vec::new();
        for member in members {
            let field = FieldRef::aliased(member, "lastUpdatedStamp");
            let mut ands = Vec::new();
            if let Some(from) = from {
                ands.push(Condition::or(vec![
                    Condition::is_null(field.clone()),
                    Condition::greater_equal(field.clone(), Value::Timestamp(from)),
                ]));
            }
            if let Some(thru) = thru {
                ands.push(Condition::or(vec![
                    Condition::is_null(field.clone()),
                    Condition::less(field, Value::Timestamp(thru)),
                ]));
            }
            ors.push(Condition::and(ands));
        }
        conditions.push(Condition::or(ors));
    }
    conditions.extend(condition);
    let condition = match conditions.len() {
        0 => None,
        1 => conditions.pop(),
        _ => Some(Condition::and(conditions)),
    };
    let order = info
        .primary_pk
        .iter()
        .map(|name| OrderBy::asc(FieldRef::new(pk_alias(name))))
        .collect();
    Ok((view, condition, order))
}

pub(crate) fn document_condition(cond: &DocCondition) -> Result<Condition, Error> {
    let field = FieldRef::new(cond.field_alias.clone());
    if let Some(to_alias) = &cond.to_field_alias {
        let op = match cond.operator.as_str() {
            "not-equals" => moqui_db::sql::CompareOp::NotEquals,
            "less" | "less-than" => moqui_db::sql::CompareOp::Less,
            "greater" | "greater-than" => moqui_db::sql::CompareOp::Greater,
            "less-equals" | "less-than-equal-to" => moqui_db::sql::CompareOp::LessEqual,
            "greater-equals" | "greater-than-equal-to" => moqui_db::sql::CompareOp::GreaterEqual,
            _ => moqui_db::sql::CompareOp::Equals,
        };
        return Ok(Condition::compare_fields(field, op, FieldRef::new(to_alias.clone())));
    }
    let value = cond.field_value.clone().map_or(Value::Null, Value::String);
    let list = || -> Vec<Value> {
        cond.field_value
            .as_deref()
            .unwrap_or_default()
            .split(',')
            .map(|part| Value::string(part.trim()))
            .collect()
    };
    Ok(match cond.operator.as_str() {
        "equals" | "" => Condition::equals(field, value),
        "not-equals" => Condition::not_equals(field, value),
        "less" | "less-than" => Condition::less(field, value),
        "greater" | "greater-than" => Condition::greater(field, value),
        "less-equals" | "less-than-equal-to" => Condition::less_equal(field, value),
        "greater-equals" | "greater-than-equal-to" => Condition::greater_equal(field, value),
        "in" => Condition::is_in(field, list()),
        "not-in" => Condition::not_in(field, list()),
        "like" => Condition::like(field, value),
        "not-like" => Condition::not_like(field, value),
        "contains" => Condition::contains(field, value),
        "not-contains" => Condition::not_contains(field, value),
        "begins" => Condition::begins(field, value),
        "is-null" => Condition::is_null(field),
        "is-not-null" => Condition::is_not_null(field),
        other => {
            return Err(Error::new(format!(
                "DataDocument condition operator {other} on {} is not supported",
                cond.field_alias
            )));
        }
    })
}

#[cfg(test)]
fn merge_rows(info: &DocumentInfo, rows: &[BTreeMap<String, Value>], stamp: Timestamp) -> Vec<Document> {
    let mut merger = DocMerger::new(info, stamp);
    for row in rows {
        merger.add(row);
    }
    merger.finish()
}

/// The documents of a view's rows, each row merged in as it comes.
struct DocMerger<'a> {
    info: &'a DocumentInfo,
    stamp_text: String,
    docs: IndexMap<String, (Document, ChildIndex)>,
    rows: usize,
}

impl<'a> DocMerger<'a> {
    fn new(info: &'a DocumentInfo, stamp: Timestamp) -> Self {
        Self {
            info,
            stamp_text: stamp.to_string(),
            docs: IndexMap::new(),
            rows: 0,
        }
    }

    fn add(&mut self, row: &BTreeMap<String, Value>) {
        let info = self.info;
        let id = info.doc_id(row);
        // Without every primary key aliased, Java does not merge: each row is its own document.
        let key = if info.has_all_primary_pks {
            id.clone()
        } else {
            self.rows.to_string()
        };
        self.rows += 1;
        let stamp_text = &self.stamp_text;
        let (doc, index) = self.docs.entry(key).or_insert_with(|| {
            let mut doc = Document::default();
            doc.insert("_type".to_string(), Value::string(&info.data_document_id));
            if !id.is_empty() {
                doc.insert("_id".to_string(), Value::string(&id));
            }
            doc.insert("_timestamp".to_string(), Value::string(stamp_text));
            if let Some(index) = &info.index_name {
                doc.insert("_index".to_string(), Value::string(index));
            }
            doc.insert("_entity".to_string(), Value::string(&info.primary_entity_label));
            set_fields(&info.root, row, &mut doc);
            (doc, ChildIndex::default())
        });
        populate_related(&info.root, row, doc, index);
    }

    fn finish(self) -> Vec<Document> {
        self.docs.into_values().map(|(doc, _)| doc).collect()
    }
}

/// The type-many children of one map, by the document alias of each list on it, so a row finds the child it joins
/// without comparing it with every child before it (plans/archive/High-Level-Review.md HL-001). Kept for one assembly only.
#[derive(Default)]
struct ChildIndex {
    lists: HashMap<String, ListIndex>,
}

#[derive(Default)]
struct ListIndex {
    /// Positions in the list by the hash of each child's direct fields ([`child_hash`]), in insertion order.
    buckets: HashMap<u64, Vec<usize>>,
    /// The index of each child's own lists, by position in the list.
    children: Vec<ChildIndex>,
}

/// The hash of a row's direct, non-expression fields of `node`, a missing one as null: equal to the hash of a child
/// those fields match. The hash only narrows the search; a candidate still matches only as [`child_matches`] says.
/// It stays the child's while the child grows: a later write into the child map comes from a row that joined it,
/// whose value for each direct alias is the child's own (a type-one descendant that reuses the alias writes that same
/// value) or null, which is not written.
fn child_hash(node: &FieldNode, row: &BTreeMap<String, Value>) -> u64 {
    use std::hash::Hasher;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    for field in node.fields.iter().filter(|field| !field.is_expression) {
        hash_value(row.get(&field.alias).unwrap_or(&Value::Null), &mut hasher);
    }
    hasher.finish()
}

/// A hash that agrees with `Value`'s equality (`java_equals`): equal values hash alike. A map hashes by its length
/// alone, as its equality ignores order.
fn hash_value(value: &Value, state: &mut impl std::hash::Hasher) {
    use std::hash::Hash;
    std::mem::discriminant(value).hash(state);
    match value {
        Value::Null => {}
        Value::String(text) => text.hash(state),
        Value::Bool(flag) => flag.hash(state),
        Value::I32(number) => number.hash(state),
        Value::I64(number) => number.hash(state),
        Value::F64(number) => number.to_bits().hash(state),
        Value::Decimal(number) => {
            number.mantissa().hash(state);
            number.scale().hash(state);
        }
        Value::Timestamp(stamp) => stamp.hash(state),
        Value::Date(date) => date.hash(state),
        Value::Time(time) => time.hash(state),
        Value::Bytes(bytes) => bytes.hash(state),
        Value::List(items) => {
            items.len().hash(state);
            for item in items {
                hash_value(item, state);
            }
        }
        Value::Map(entries) => entries.len().hash(state),
        Value::Object(object) => std::sync::Arc::as_ptr(&object.0).cast::<()>().hash(state),
    }
}

/// `candidate` is the child of `node` that `row` joins: each direct, non-expression field equal, a missing one as null.
fn child_matches(node: &FieldNode, candidate: Option<&Value>, row: &BTreeMap<String, Value>) -> bool {
    #[cfg(test)]
    tests::COMPARED.with(|compared| compared.set(compared.get() + 1));
    let Some(Value::Map(candidate)) = candidate else {
        return false;
    };
    node.fields.iter().filter(|field| !field.is_expression).all(|field| {
        let left = candidate.get(&field.alias).unwrap_or(&Value::Null);
        let right = row.get(&field.alias).unwrap_or(&Value::Null);
        left == right
    })
}

fn set_fields(node: &FieldNode, row: &BTreeMap<String, Value>, target: &mut Document) {
    for field in &node.fields {
        if field.is_expression {
            continue;
        }
        if let Some(value) = row.get(&field.alias) {
            if !value.is_null() {
                target.insert(field.alias.clone(), value.clone());
            }
        }
    }
}

/// `populateDataDocRelatedMap`: type-one children set fields on `target`; a type-many child
/// joins the first list entry whose direct fields match this row, or adds one. `index` is `target`'s [`ChildIndex`].
fn populate_related(node: &FieldNode, row: &BTreeMap<String, Value>, target: &mut Document, index: &mut ChildIndex) {
    for rel in &node.relationships {
        if rel.type_one {
            set_fields(&rel.node, row, target);
            populate_related(&rel.node, row, target, index);
            continue;
        }
        let hash = child_hash(&rel.node, row);
        let list_index = index.lists.entry(rel.document_alias.clone()).or_default();
        if let Some(Value::List(list)) = target.get_mut(&rel.document_alias) {
            // The bucket holds positions in insertion order, so the first match is the linear search's.
            let found = list_index.buckets.get(&hash).and_then(|positions| {
                positions
                    .iter()
                    .copied()
                    .find(|&at| child_matches(&rel.node, list.get(at), row))
            });
            if let Some(at) = found {
                if let (Some(Value::Map(existing)), Some(child_index)) =
                    (list.get_mut(at), list_index.children.get_mut(at))
                {
                    populate_related(&rel.node, row, existing, child_index);
                }
                continue;
            }
        }
        let mut child = Document::default();
        let mut child_index = ChildIndex::default();
        set_fields(&rel.node, row, &mut child);
        populate_related(&rel.node, row, &mut child, &mut child_index);
        if child.is_empty() {
            continue;
        }
        let at = match target.get_mut(&rel.document_alias) {
            Some(Value::List(list)) => {
                list.push(Value::Map(child));
                list.len() - 1
            }
            _ => {
                target.insert(rel.document_alias.clone(), Value::List(vec![Value::Map(child)]));
                // A value under the alias that was not this list is replaced, and so is its index.
                *list_index = ListIndex::default();
                0
            }
        };
        list_index.buckets.entry(hash).or_default().push(at);
        if list_index.children.len() <= at {
            list_index.children.resize_with(at, ChildIndex::default);
            list_index.children.push(child_index);
        } else {
            list_index.children[at] = child_index;
        }
    }
}

fn post_process(facade: &EntityFacade, info: &DocumentInfo, docs: Vec<Document>) -> Result<Vec<Document>, Error> {
    let mut out = Vec::with_capacity(docs.len());
    for mut doc in docs {
        if let Some(service) = &info.manual_data_service {
            match manual_data(service, info, doc) {
                Some(kept) => doc = kept,
                None => continue,
            }
        }
        if info.has_expression {
            run_expressions(facade, &info.root, &mut doc, None);
        }
        if post_conditions_pass(info, &doc) {
            out.push(doc);
        }
    }
    Ok(out)
}

/// `doc` as manual data service `service` makes it; `None` when the service says its source is gone (`deleted`): it is
/// left out, so a feed takes it out of the index as a record that no longer assembles.
fn manual_data(service: &str, info: &DocumentInfo, doc: Document) -> Option<Document> {
    let mut params = BTreeMap::new();
    params.insert("dataDocumentId".to_string(), Value::string(&info.data_document_id));
    params.insert("document".to_string(), Value::Map(doc.clone()));
    match crate::hooks::call(service, &params, false) {
        Ok(result) => {
            // As Java: errors the call left are logged and cleared, and the document stays as it was.
            if let Some(errors) = (crate::hooks::get().take_errors)() {
                tracing::error!(
                    document = %info.data_document_id,
                    service,
                    "Error calling manual data service, document may be missing data: {errors}"
                );
                return Some(doc);
            }
            if matches!(result.get("deleted"), Some(Value::Bool(true))) {
                tracing::debug!(
                    document = %info.data_document_id,
                    id = %doc.get("_id").map(moqui_lib::object::to_plain_string).unwrap_or_default(),
                    "the document's source is gone: it is left out of the index"
                );
                return None;
            }
            match result.get("document") {
                Some(Value::Map(out)) if !out.is_empty() => Some(out.clone()),
                _ => Some(doc),
            }
        }
        Err(err) => {
            tracing::error!(
                document = %info.data_document_id,
                service,
                error = %err,
                "Error calling manual data service, document may be missing data"
            );
            Some(doc)
        }
    }
}

/// `runDocExpressions`: an expression sees its own map plus every parent map above it.
fn run_expressions(facade: &EntityFacade, node: &FieldNode, doc: &mut Document, parents: Option<&Document>) {
    for rel in &node.relationships {
        if rel.type_one {
            run_expressions(facade, &rel.node, doc, parents);
            continue;
        }
        let mut merged = parents.cloned().unwrap_or_default();
        for (key, value) in doc.iter() {
            merged.insert(key.clone(), value.clone());
        }
        if let Some(Value::List(children)) = doc.get_mut(&rel.document_alias) {
            for child in children.iter_mut() {
                if let Value::Map(child) = child {
                    run_expressions(facade, &rel.node, child, Some(&merged));
                }
            }
        }
    }
    for field in &node.fields {
        if !field.is_expression {
            continue;
        }
        let _frame = crate::hooks::ScriptFrame::push();
        let mut ok = true;
        for (key, value) in parents.into_iter().flat_map(|map| map.iter()).chain(doc.iter()) {
            if crate::hooks::set_name(key, value.clone()).is_err() {
                ok = false;
            }
        }
        if !ok {
            continue;
        }
        match crate::hooks::eval(&field.path_element) {
            Ok(Value::Null) => {}
            Ok(value) => {
                doc.insert(field.alias.clone(), expression_value(field, value));
            }
            Err(err) => tracing::error!(
                expression = %field.path_element,
                error = %err,
                "Error evaluating DataDocumentField expression"
            ),
        }
    }
    let _ = facade;
}

/// A `date` expression field's value as a timestamp: a date or timestamp reaches a script as epoch millis, so an
/// expression that returns one returns millis, as text or a number.
fn expression_value(field: &DocField, value: Value) -> Value {
    if field.field_type.as_deref() != Some("date") {
        return value;
    }
    let millis = match &value {
        Value::String(text) => text.trim().parse::<i64>().ok(),
        Value::I64(millis) => Some(*millis),
        Value::I32(millis) => Some(i64::from(*millis)),
        Value::F64(millis) if millis.fract() == 0.0 => Some(*millis as i64),
        _ => None,
    };
    match millis {
        Some(millis) => moqui_lib::object::basic_convert(&Value::I64(millis), "Timestamp").value,
        None => value,
    }
}

/// A post-query condition must find `fieldValue` among the values of that alias anywhere in the
/// document. With no `fieldValue`, the alias must be absent.
fn post_conditions_pass(info: &DocumentInfo, doc: &Document) -> bool {
    for cond in info.conditions.iter().filter(|cond| cond.post_query) {
        let mut found = Vec::new();
        collect_values(&cond.field_alias, doc, &mut found);
        match &cond.field_value {
            None => {
                if !found.is_empty() {
                    return false;
                }
            }
            Some(expected) => {
                if !found.iter().any(|value| typed_equals(value, expected)) {
                    return false;
                }
            }
        }
    }
    true
}

/// Java's `fieldValue.asType(value.class) in valueSet`: the condition text converted to the type of the document
/// value, then compared, so `5` matches a number `5.00` and a date in any form the conversion reads.
fn typed_equals(value: &Value, expected: &str) -> bool {
    let java_type = match value {
        Value::Decimal(_) => "BigDecimal",
        Value::I32(_) => "Integer",
        Value::I64(_) => "Long",
        Value::F64(_) => "Double",
        Value::Bool(_) => "Boolean",
        Value::Timestamp(_) => "Timestamp",
        Value::Date(_) => "Date",
        Value::Time(_) => "Time",
        _ => return to_plain_string(value) == expected,
    };
    let converted = crate::hooks::basic_convert(&Value::string(expected), java_type).value;
    matches!(
        moqui_lib::object::compare_obj(value, &converted),
        Ok(std::cmp::Ordering::Equal)
    ) || to_plain_string(value) == expected
}

fn collect_values(name: &str, map: &Document, out: &mut Vec<Value>) {
    for (key, value) in map {
        match value {
            Value::Map(child) => collect_values(name, child, out),
            Value::List(items) => {
                for item in items {
                    if let Value::Map(child) = item {
                        collect_values(name, child, out);
                    }
                }
            }
            other if key == name && !other.is_null() => out.push(other.clone()),
            _ => {}
        }
    }
}

fn text(value: Option<&Value>) -> Option<String> {
    match value {
        Some(Value::Null) | None => None,
        Some(value) => {
            let text = to_plain_string(value);
            if text.is_empty() {
                None
            } else {
                Some(text)
            }
        }
    }
}

#[cfg(test)]
#[path = "document_tests.rs"]
mod tests;
