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
//! What a data file would load, for one who looks at the file and loads nothing: its top records as the readers here take them,
//! with comments gone, entities and escapes resolved and the fields in order, each with the data type it loads for. Two texts
//! of one file load the same when these are the same, however they are written.

use std::fmt::Write as _;

use moqui_lib::error::Error;
use moqui_lib::node::MNode;

use super::csv::{plain_reader, record_blank};
use super::json::{json_documents, json_object_string, parse_json, Json};
use super::loader::{data_service_name, element_key, shape_of};
use super::xml::{collect_data_blocks, is_data_root};
use crate::entity::facade::EntityFacade;

/// A top record of a data file, or a service it calls.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct DataRow {
    /// The data type it loads for; `None` for whatever is asked for.
    pub file_type: Option<String>,
    /// The entity or service with all its fields and the records in it, and for each the whole name of its entity, where
    /// `facade` has it.
    pub text: String,
    /// A short name in it that `facade` knows as no entity, relationship or service: what it loads is not known.
    pub unknown: Option<String>,
    /// The service that it calls, where it is no record.
    pub service: Option<String>,
}

/// The rows of the data file `name`, by its extension, with `text` in it. Those of an XML file that holds no data, as a screen,
/// are none, and so are a file's of no kind that is loaded.
///
/// # Errors
///
/// When it cannot be read whole: the loader may still take what comes before the fault.
pub fn data_rows(facade: Option<&EntityFacade>, name: &str, text: &str) -> Result<Vec<DataRow>, Error> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lower = name.to_ascii_lowercase();
    if lower.ends_with(".xml") {
        xml_rows(facade, name, text)
    } else if lower.ends_with(".csv") {
        csv_rows(facade, text)
    } else if lower.ends_with(".json") {
        json_rows(facade, text)
    } else {
        Ok(Vec::new())
    }
}

/// A row while it is written down.
struct Writing<'a> {
    facade: Option<&'a EntityFacade>,
    row: DataRow,
}

impl<'a> Writing<'a> {
    fn new(facade: Option<&'a EntityFacade>, file_type: Option<&str>) -> Self {
        Self {
            facade,
            row: DataRow {
                file_type: file_type.map(str::to_string),
                text: String::new(),
                unknown: None,
                service: None,
            },
        }
    }

    fn put(&mut self, name: &str, value: &str) {
        let _ = write!(self.row.text, " {name}={value:?}");
    }

    /// Begin a record by `key`, which is in one of the entity `parent` or at the top: the whole name of its entity.
    fn open(&mut self, parent: Option<&str>, key: &str) -> Option<String> {
        let entity = self.facade.and_then(|facade| {
            let related = parent.and_then(|parent| {
                let shape = shape_of(facade, parent).ok()?;
                shape.relations.get(key).map(|found| found.related.clone())
            });
            let named = related.as_deref().unwrap_or(key);
            shape_of(facade, named).ok().map(|shape| shape.full_name.clone())
        });
        if parent.is_none() && entity.is_none() && self.row.text.is_empty() {
            self.row.service = data_service_name(key);
        }
        if let Some(facade) = self.facade.filter(|_| entity.is_none()) {
            // a field's own element, a service, or a name of its package, which says what it is
            let field =
                parent.is_some_and(|parent| shape_of(facade, parent).is_ok_and(|shape| shape.fields.contains_key(key)));
            if !field && !key.contains('.') && data_service_name(key).is_none() {
                self.row.unknown.get_or_insert_with(|| key.to_string());
            }
        }
        let _ = write!(self.row.text, " <{key}");
        if let Some(entity) = entity.as_ref().filter(|entity| *entity != key) {
            let _ = write!(self.row.text, " is {entity}");
        }
        entity
    }

    fn close(&mut self) {
        self.row.text.push_str(" >");
    }

    fn element(&mut self, parent: Option<&str>, node: &MNode) {
        let entity = self.open(parent, &element_key(&node.name()));
        let mut attributes = node.attributes();
        attributes.sort();
        for (name, value) in &attributes {
            self.put(name, value);
        }
        if let Some(text) = node.text().filter(|text| !text.trim().is_empty()) {
            self.put("text", &text);
        }
        for child in node.child_iter() {
            self.element(entity.as_deref(), &child);
        }
        self.close();
    }

    fn object(&mut self, parent: Option<&str>, key: &str, pairs: &[(String, Json)]) {
        let entity = self.open(parent, key);
        for (name, value) in pairs {
            match value {
                Json::Object(pairs) => self.object(entity.as_deref(), name, pairs),
                Json::Array(values) => {
                    for value in values {
                        match value {
                            Json::Object(pairs) => self.object(entity.as_deref(), name, pairs),
                            other => self.put(name, &scalar(other)),
                        }
                    }
                }
                other => self.put(name, &scalar(other)),
            }
        }
        self.close();
    }
}

fn scalar(value: &Json) -> String {
    match value {
        Json::Null => "null".to_string(),
        Json::Bool(value) => value.to_string(),
        Json::Number(text) | Json::String(text) => text.clone(),
        Json::Array(values) => values.iter().map(scalar).collect::<Vec<_>>().join(","),
        Json::Object(_) => "{}".to_string(),
    }
}

fn xml_rows(facade: Option<&EntityFacade>, name: &str, text: &str) -> Result<Vec<DataRow>, Error> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let root = MNode::parse_text_raw(name, text)?;
    let mut blocks = Vec::new();
    if is_data_root(&root.name()) {
        blocks.push(root);
    } else {
        collect_data_blocks(&root, &mut blocks);
    }
    let mut rows = Vec::new();
    for block in blocks {
        let file_type = if block.has_name("seed-data") {
            Some("seed".to_string())
        } else {
            block.attribute("type").filter(|value| !value.is_empty())
        };
        for child in block.child_iter() {
            let mut writing = Writing::new(facade, file_type.as_deref());
            writing.element(None, &child);
            rows.push(writing.row);
        }
    }
    Ok(rows)
}

fn json_rows(facade: Option<&EntityFacade>, text: &str) -> Result<Vec<DataRow>, Error> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let (file_type, values) = json_documents(parse_json(text)?)?;
    let each = values.iter().filter_map(|value| {
        let Json::Object(pairs) = value else {
            return None;
        };
        // one with no entity fails as it loads
        let entity = json_object_string(pairs, "_entity")?;
        let mut writing = Writing::new(facade, file_type.as_deref());
        writing.object(None, &entity, pairs);
        Some(writing.row)
    });
    Ok(each.collect())
}

fn csv_rows(facade: Option<&EntityFacade>, text: &str) -> Result<Vec<DataRow>, Error> {
    let mut records = Vec::new();
    for record in plain_reader(text.as_bytes()).records() {
        let record = record.map_err(|err| Error::new("could not read csv").with_source(err))?;
        if !record_blank(&record) {
            records.push(record);
        }
    }
    let mut records = records.iter();
    let (Some(first), Some(header)) = (records.next(), records.next()) else {
        return Ok(Vec::new());
    };
    let file_type = first.get(1).filter(|value| !value.is_empty());
    let each = records.map(|record| {
        let mut writing = Writing::new(facade, file_type);
        writing.open(None, first.get(0).unwrap_or_default());
        for (at, value) in record.iter().enumerate() {
            writing.put(header.get(at).unwrap_or_default(), value);
        }
        writing.close();
        writing.row
    });
    Ok(each.collect())
}
