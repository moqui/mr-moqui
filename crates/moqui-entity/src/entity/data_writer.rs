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

//! `EntityDataWriterImpl`: write the records of a set of entities as entity XML, JSON, or CSV, to text, one file, a
//! directory with a file per entity, or a zip of either. The record shapes are those of the entity REST writer in
//! `query_rest`. A file that is there already is a message error and writes nothing, as in Java.
//!
//! Each entity is read through a cursor and written as it is read, a chunk of records at a time, so neither a table
//! nor the whole export is held in memory. Records written with their dependents are the exception: one entity's
//! records are read first. Zip entries are deflated, with zip64 past 4 GiB.

use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Duration;

use moqui_lib::error::Error;
use moqui_lib::object::Value;
use zip::result::ZipError;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipWriter};

use super::facade::EntityFacade;
use super::find::EntityFind;
use super::query_rest::{counted_ciphertext_fields, csv_cell, data_body, LeftOut, RecordGuard};
use super::sensitive;
use super::sequence::SEQUENCE_ENTITY;
use crate::transaction::TransactionAttribute;
use moqui_db::model::{EntityDefinition, EntityModel};
use moqui_db::sql::Condition;

/// Records rendered and written at a time.
const CHUNK: usize = 500;
/// Transaction timeout for reading one entity, as `EntityDataWriterImpl`'s `txTimeout`.
const READ_TIMEOUT: Duration = Duration::from_secs(3600);

/// The output format, `EntityDataWriter.FileType`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DataFileType {
    Xml,
    Json,
    Csv,
}

impl DataFileType {
    /// `FileType.valueOf`: XML, JSON, or CSV, in any case.
    ///
    /// # Errors
    ///
    /// Returns an error for any other name.
    pub fn parse(text: &str) -> Result<Self, Error> {
        match text.trim().to_ascii_uppercase().as_str() {
            "XML" => Ok(Self::Xml),
            "JSON" => Ok(Self::Json),
            "CSV" => Ok(Self::Csv),
            other => Err(Error::new(format!("file type {other} is not XML, JSON, or CSV"))),
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Xml => "xml",
            Self::Json => "json",
            Self::Csv => "csv",
        }
    }

    fn from_name(name: &str) -> Option<Self> {
        if name.ends_with(".json") {
            Some(Self::Json)
        } else if name.ends_with(".xml") {
            Some(Self::Xml)
        } else if name.ends_with(".csv") {
            Some(Self::Csv)
        } else {
            None
        }
    }
}

/// The keyring's entity, written first in a full backup.
pub(crate) const KEYRING_ENTITY: &str = "moqui.security.SecretKeyring";

/// A data writer: the Java builder's settings, then one of the write methods.
#[derive(Clone)]
pub struct EntityDataWriter {
    facade: EntityFacade,
    file_type: DataFileType,
    entity_names: Vec<String>,
    skip_entity_names: Vec<String>,
    dependent_levels: i64,
    master: Option<String>,
    prefix: String,
    filter_map: BTreeMap<String, Value>,
    order_by: Vec<String>,
    from_date: Option<Value>,
    thru_date: Option<Value>,
    iso_date_time: bool,
    table_column_names: bool,
    formula_guard: bool,
    /// Every entity and field, for a full backup; else the restricted entities and the secret fields are left out.
    full: bool,
    /// The values the file being written is without ([`Self::note_left_out`]).
    left_out: std::cell::RefCell<LeftOut>,
    /// See [`Self::left_out`].
    said: Option<String>,
}

impl EntityDataWriter {
    pub fn new(facade: &EntityFacade) -> Self {
        Self {
            facade: facade.clone(),
            file_type: DataFileType::Xml,
            entity_names: Vec::new(),
            skip_entity_names: Vec::new(),
            dependent_levels: 0,
            master: None,
            prefix: String::new(),
            filter_map: BTreeMap::new(),
            order_by: Vec::new(),
            from_date: None,
            thru_date: None,
            iso_date_time: false,
            table_column_names: false,
            formula_guard: false,
            full: false,
            left_out: std::cell::RefCell::default(),
            said: None,
        }
    }

    pub fn file_type(&mut self, file_type: DataFileType) -> &mut Self {
        self.file_type = file_type;
        self
    }

    pub fn entity_name(&mut self, name: &str) -> &mut Self {
        if !self.entity_names.iter().any(|known| known == name) {
            self.entity_names.push(name.to_string());
        }
        self
    }

    pub fn skip_entity_name(&mut self, name: &str) -> &mut Self {
        if !self.skip_entity_names.iter().any(|known| known == name) {
            self.skip_entity_names.push(name.to_string());
        }
        self
    }

    /// Every entity that is not a view, without the names added before (Java's `allEntities`), each after the entities
    /// its foreign keys name ([`related_first`]).
    pub fn all_entities(&mut self) -> &mut Self {
        let added = std::mem::take(&mut self.entity_names);
        self.entity_names = self.facade.with_model(related_first);
        self.entity_names.retain(|name| !added.contains(name));
        self
    }

    pub fn dependent_levels(&mut self, levels: i64) -> &mut Self {
        self.dependent_levels = levels;
        self
    }

    pub fn master(&mut self, name: &str) -> &mut Self {
        self.master = Some(name.to_string()).filter(|name| !name.is_empty());
        self
    }

    pub fn prefix(&mut self, prefix: &str) -> &mut Self {
        prefix.clone_into(&mut self.prefix);
        self
    }

    pub fn filter_map(&mut self, map: BTreeMap<String, Value>) -> &mut Self {
        self.filter_map.extend(map);
        self
    }

    pub fn order_by(&mut self, field: &str) -> &mut Self {
        self.order_by.push(field.to_string());
        self
    }

    pub fn from_date(&mut self, stamp: Value) -> &mut Self {
        self.from_date = Some(stamp).filter(|value| !value.is_null());
        self
    }

    pub fn thru_date(&mut self, stamp: Value) -> &mut Self {
        self.thru_date = Some(stamp).filter(|value| !value.is_null());
        self
    }

    pub fn iso_date_time(&mut self, iso: bool) -> &mut Self {
        self.iso_date_time = iso;
        self
    }

    pub fn table_column_names(&mut self, table_columns: bool) -> &mut Self {
        self.table_column_names = table_columns;
        self
    }

    /// A CSV for a person to open in a spreadsheet: no cell can start a formula ([`moqui_lib::string::csv_formula_guarded`]).
    /// A CSV to load back is written without, as the apostrophe would be loaded as text.
    pub fn formula_guard(&mut self, guard: bool) -> &mut Self {
        self.formula_guard = guard;
        self
    }

    /// Every entity and every field: a full backup, for a caller that holds the sealed `ADMIN_BACKUP_DOWNLOAD`, each
    /// encrypted field as its stored ciphertext, which only this keyring opens (plans/archive/Sealed-Secrets.md §3.10). Without
    /// it the entities generic access does not read (identity-admin, secret-config, audit, a view over one) are not
    /// written, and neither are the password and encrypted fields of the others (plans/archive/Security-Review-Medium.md
    /// SEC-TLS-05). No encrypted field is decrypted to write either.
    pub fn full(&mut self, full: bool) -> &mut Self {
        self.full = full;
        self
    }

    /// What the full backup written last is without, for the caller to say; `None` when it has every value, and for a
    /// file of the other kind, which leaves each such field out by rule. A value of an encrypted field that is not in the
    /// current format (one of Moqui Java, or plain text) is carried neither in clear nor as a text that a load would take
    /// for the value itself, so a restore of the file would lose it. The file is written all the same.
    pub fn left_out(&self) -> Option<&str> {
        self.said.as_deref()
    }

    /// Take what the file just written is without as [`Self::left_out`], and log it.
    fn note_left_out(&mut self) {
        self.said = None;
        let left_out = self.left_out.take();
        if !self.full || left_out.is_empty() {
            return;
        }
        let count: u64 = left_out.values().sum();
        let names: Vec<String> = left_out
            .iter()
            .map(|(name, count)| format!("{name} ({count})"))
            .collect();
        let text = format!(
            "The backup is not complete: it is without {count} values of encrypted fields that are not in this server's \
             format: {}. Move them to it with org.moqui.impl.EntityServices.rewrap#EncryptedFields, then make the \
             backup again",
            names.join(", ")
        );
        tracing::error!("{text}");
        self.said = Some(text);
    }

    fn guard(&self) -> RecordGuard {
        if self.full {
            RecordGuard::Backup
        } else {
            RecordGuard::File
        }
    }

    /// The fields of `name` this writer leaves out: none for a full backup.
    fn hidden_fields(&self, name: &str) -> Option<sensitive::GenericAccess> {
        (!self.full).then(|| sensitive::generic_access(&self.facade, name))
    }

    fn active_names(&self) -> Vec<String> {
        let mut refused = Vec::new();
        let mut names: Vec<String> = self
            .entity_names
            .iter()
            .filter(|name| !self.skip_entity_names.contains(name))
            .filter(|name| {
                let read = self.full || !sensitive::is_restricted_entity_or_view(&self.facade, name);
                if !read {
                    refused.push(name.as_str());
                }
                read
            })
            .cloned()
            .collect();
        if !refused.is_empty() {
            add_message(format!(
                "Not written without a full backup (ADMIN_BACKUP_DOWNLOAD): {}",
                refused.join(", ")
            ));
        }
        // a full backup carries the keyring's rows first, so a restore holds the keys before the values written under them
        // (plans/archive/Sealed-Secrets.md §3.10): a clean database under the same seal otherwise makes a key of its own first.
        // Then the sequences, so the ids a restore takes (the authorization history's) are past those of the records after
        if self.full {
            for first in [SEQUENCE_ENTITY, KEYRING_ENTITY] {
                if let Some(at) = names.iter().position(|name| name == first) {
                    let name = names.remove(at);
                    names.insert(0, name);
                }
            }
        }
        names
    }

    /// `writer`: every record in one document. Returns the text and how many records it has. As Java, a failure (CSV
    /// asked for more than one entity, an entity not defined, a find that fails) is logged and a message error, and
    /// what was written so far comes back with a count of 0.
    ///
    /// # Errors
    ///
    /// None at present; the `Result` is kept for callers.
    pub fn text(&mut self) -> Result<(String, u64), Error> {
        let names = self.active_names();
        if self.file_type == DataFileType::Csv && names.len() != 1 {
            add_error("Cannot write to single CSV file with multiple entity names");
            return Ok((String::new(), 0));
        }
        let mut out = Vec::new();
        // As Java's `writer`: records that cannot be read are logged and a message error, and the text written so far
        // is returned.
        let written = match self.write_document(&names, &mut out) {
            Ok(written) => written,
            Err(err) => write_failed("text", &err),
        };
        self.note_left_out();
        Ok((String::from_utf8_lossy(&out).into_owned(), written))
    }

    /// `file`: one file. The extension of the name sets the type.
    ///
    /// A file that cannot be written, or records that cannot be read, are logged and a message error, and 0 is
    /// returned, as in Java.
    pub fn file(&mut self, filename: &str) -> Result<u64, Error> {
        super::fence::check_effect(super::fence::Effect::Resource, filename)?;
        if Path::new(filename).exists() {
            add_error(format!("File {filename} already exists."));
            return Ok(0);
        }
        if let Some(kind) = DataFileType::from_name(filename) {
            self.file_type = kind;
        }
        let names = self.active_names();
        if self.file_type == DataFileType::Csv && names.len() > 1 {
            add_error("Cannot write to single CSV file with multiple entity names");
            return Ok(0);
        }
        // As Java's `createNewFile`, the parent directory must be there.
        let written = match write_new(Path::new(filename), false, |out| self.write_document(&names, out)) {
            Ok(written) => written,
            Err(err) => return Ok(write_failed(filename, &err)),
        };
        add_message(format!("Wrote {written} records to file {filename}"));
        self.note_left_out();
        Ok(written)
    }

    /// `zipFile`: one file inside a new zip. The extension of the name in the zip sets the type.
    ///
    /// A zip that cannot be written, or records that cannot be read, are logged and a message error, and 0 is
    /// returned, as in Java.
    pub fn zip_file(&mut self, filename_within_zip: &str, zip_filename: &str) -> Result<u64, Error> {
        super::fence::check_effect(super::fence::Effect::Resource, zip_filename)?;
        if Path::new(zip_filename).exists() {
            add_error(format!("File {zip_filename} already exists."));
            return Ok(0);
        }
        if let Some(kind) = DataFileType::from_name(filename_within_zip) {
            self.file_type = kind;
        }
        let names = self.active_names();
        if self.file_type == DataFileType::Csv && names.len() > 1 {
            add_error("Cannot write to single CSV file with multiple entity names");
            return Ok(0);
        }
        let written = write_new(Path::new(zip_filename), true, |out| {
            let mut zip = ZipWriter::new(out);
            zip.start_file(filename_within_zip, entry_options())
                .map_err(|err| zip_error(zip_filename, err))?;
            let written = self.write_document(&names, &mut zip)?;
            zip.finish().map_err(|err| zip_error(zip_filename, err))?;
            Ok(written)
        });
        let written = match written {
            Ok(written) => written,
            Err(err) => return Ok(write_failed(zip_filename, &err)),
        };
        add_message(format!("Wrote {written} records to file {zip_filename}"));
        self.note_left_out();
        Ok(written)
    }

    /// `directory`: a file per entity that has records, named for the entity. A file that is there already is
    /// skipped with a message error.
    ///
    /// An entity whose file cannot be written is logged and a message error, and the other entities are still written.
    /// As Java's `mkdir`, only the last directory of the path is created; when that fails it is a message error.
    ///
    /// # Errors
    ///
    /// None: as in Java, each failure is a message error and the count is of what was written.
    pub fn directory(&mut self, path: &str) -> Result<u64, Error> {
        super::fence::check_effect(super::fence::Effect::Resource, path)?;
        let dir = Path::new(path);
        if !dir.exists() {
            if let Err(err) = std::fs::create_dir(dir) {
                tracing::warn!(error = %err, "could not create data directory {path}");
            }
        }
        if !dir.is_dir() {
            add_error(format!("Path {path} is not a directory."));
            return Ok(0);
        }
        let mut written = 0;
        // An entity that cannot be written is logged and a message error; the other entities are still written.
        for name in self.active_names() {
            match self.has_records(&name) {
                Ok(true) => {}
                Ok(false) => continue,
                Err(err) => {
                    write_failed(&format!("{path} for entity {name}"), &err);
                    continue;
                }
            }
            let filename = format!("{path}/{name}.{}", self.file_type.extension());
            if Path::new(&filename).exists() {
                add_error(format!("File {filename} already exists, skipping entity {name}."));
                continue;
            }
            match write_new(Path::new(&filename), false, |out| self.write_entity_file(&name, out)) {
                Ok(count) => {
                    add_message(format!("Wrote {count} records to file {filename}"));
                    written += count;
                }
                Err(err) => {
                    write_failed(&filename, &err);
                }
            }
        }
        self.note_left_out();
        Ok(written)
    }

    /// `zipDirectory`: a new zip with an entry per entity that has records, under `path_within_zip`. Each entry is
    /// written as its records are read.
    ///
    /// A zip that cannot be written, or records that cannot be read, are logged and a message error, and 0 is
    /// returned, as in Java.
    pub fn zip_directory(&mut self, path_within_zip: &str, zip_filename: &str) -> Result<u64, Error> {
        super::fence::check_effect(super::fence::Effect::Resource, zip_filename)?;
        if Path::new(zip_filename).exists() {
            add_error(format!("File {zip_filename} already exists."));
            return Ok(0);
        }
        let written = write_new(Path::new(zip_filename), true, |out| {
            let mut zip = ZipWriter::new(out);
            let mut written = 0;
            for name in self.active_names() {
                if !self.has_records(&name)? {
                    continue;
                }
                let base = if self.table_column_names {
                    self.facade
                        .with_entity(&name, |entity, _, _| Ok(entity.table_name.clone()))?
                } else {
                    name.clone()
                };
                let within = if path_within_zip.is_empty() {
                    format!("{base}.{}", self.file_type.extension())
                } else {
                    format!("{path_within_zip}/{base}.{}", self.file_type.extension())
                };
                zip.start_file(within.as_str(), entry_options())
                    .map_err(|err| zip_error(zip_filename, err))?;
                let count = self.write_entity_file(&name, &mut zip)?;
                add_message(format!("Wrote {count} records to {within}"));
                written += count;
            }
            zip.finish().map_err(|err| zip_error(zip_filename, err))?;
            Ok(written)
        });
        self.note_left_out();
        Ok(written.unwrap_or_else(|err| write_failed(zip_filename, &err)))
    }

    /// The file start, each entity's records (after its CSV header), and the file end.
    fn write_document(&self, names: &[String], out: &mut impl Write) -> Result<u64, Error> {
        write_text(out, start_file(self.file_type))?;
        let mut written = 0;
        for name in names {
            if self.file_type == DataFileType::Csv {
                write_text(out, &self.csv_header(name)?)?;
            }
            written += self.write_records(name, out)?;
        }
        write_text(out, end_file(self.file_type))?;
        Ok(written)
    }

    /// One entity as a whole file.
    fn write_entity_file(&self, name: &str, out: &mut impl Write) -> Result<u64, Error> {
        self.write_document(&[name.to_string()], out)
    }

    /// Whether the find of this entity has a record.
    fn has_records(&self, name: &str) -> Result<bool, Error> {
        let (find, _, _) = self.entity_find(name)?;
        Ok(!find.limit(1).list()?.is_empty())
    }

    /// The find of one entity, as `makeEntityFind`: the filter map, the order, and the update stamp range. Also the
    /// full name and the master definition this writer renders with, if the entity has it.
    fn entity_find(&self, name: &str) -> Result<(EntityFind, String, Option<&str>), Error> {
        let (has_stamp, full_name, masters) = self.facade.with_entity(name, |entity, _, _| {
            Ok((
                entity.has_field("lastUpdatedStamp"),
                entity.full_name.clone(),
                entity
                    .masters
                    .iter()
                    .map(|master| master.name.clone())
                    .collect::<Vec<_>>(),
            ))
        })?;
        // as stored: a service's transaction cache would give the rows opened, and every encrypted field be left out
        let mut find = self.facade.find(&full_name)?.stored();
        for (field, value) in &self.filter_map {
            find = find.condition(Condition::equals(field.as_str(), value.clone()));
        }
        for entry in &self.order_by {
            find = find.order_by_text(entry);
        }
        if has_stamp {
            if let Some(from) = &self.from_date {
                find = find.condition(Condition::greater_equal("lastUpdatedStamp", from.clone()));
            }
            if let Some(thru) = &self.thru_date {
                find = find.condition(Condition::less("lastUpdatedStamp", thru.clone()));
            }
        }
        let master = self
            .master
            .as_deref()
            .filter(|master| masters.iter().any(|known| known == master));
        Ok((find, full_name, master))
    }

    /// Write the records of one entity as they are read from a cursor, [`CHUNK`] at a time, as Java's writer iterates
    /// them. A record's dependents are read beside the cursor; on a database that runs no other query while a cursor
    /// is open (MySQL, [`EntityFacade::streams_beside_queries`]) records with dependents are read first. Returns the
    /// record count.
    fn write_records(&self, name: &str, out: &mut impl Write) -> Result<u64, Error> {
        let (find, full_name, master) = self.entity_find(name)?;
        let dependents = self.file_type != DataFileType::Csv && (master.is_some() || self.dependent_levels > 0);
        let held = dependents && !self.facade.streams_beside_queries(&full_name);
        let tx = self.facade.transactions_for(&full_name)?;
        tx.run(TransactionAttribute::UseOrBegin, Some(READ_TIMEOUT), || {
            let mut cursor = find.iterator()?;
            let mut rows = Vec::new();
            let mut count = 0_u64;
            while let Some(value) = cursor.next_value()? {
                // never opened: a full backup carries the ciphertext, a file leaves the field out
                rows.push(counted_ciphertext_fields(
                    &self.facade,
                    &value,
                    &mut self.left_out.borrow_mut(),
                ));
                if !held && rows.len() >= CHUNK {
                    count += self.write_rows(&full_name, &rows, master, out)?;
                    rows.clear();
                }
            }
            cursor.close()?;
            for chunk in rows.chunks(CHUNK) {
                count += self.write_rows(&full_name, chunk, master, out)?;
            }
            Ok(count)
        })
    }

    /// Write `rows` and return how many records that was, the nested XML records included, as Java counts them.
    fn write_rows(
        &self,
        full_name: &str,
        rows: &[crate::entity::FieldMap],
        master: Option<&str>,
        out: &mut impl Write,
    ) -> Result<u64, Error> {
        let (text, count) = self.render(full_name, rows, master)?;
        write_text(out, &text)?;
        Ok(count)
    }

    fn render(
        &self,
        full_name: &str,
        rows: &[crate::entity::FieldMap],
        master: Option<&str>,
    ) -> Result<(String, u64), Error> {
        if self.file_type == DataFileType::Csv {
            return Ok((self.csv_rows(full_name, rows)?, rows.len() as u64));
        }
        data_body(
            &self.facade,
            full_name,
            rows,
            self.file_type == DataFileType::Json,
            self.dependent_levels,
            master,
            &self.prefix,
            self.iso_date_time,
            self.guard(),
            &mut self.left_out.borrow_mut(),
        )
    }

    /// The two CSV header lines: the entity (or table) name, `export`, and the primary key fields; then every field. A
    /// view's fields are its aliases, and an alias's column name is its name underscored, as Java's `FieldInfo`.
    fn csv_header(&self, name: &str) -> Result<String, Error> {
        let table_columns = self.table_column_names;
        let hidden = self.hidden_fields(name);
        self.facade.with_entity(name, |entity, _, _| {
            let label = |name: &str| {
                if !table_columns {
                    name.to_string()
                } else if let Some(field) = entity.field(name).filter(|_| !entity.is_view) {
                    field.column_name.clone()
                } else {
                    moqui_db::model::camel_case_to_underscored(name)
                }
            };
            let mut out = if table_columns {
                entity.table_name.clone()
            } else {
                entity.full_name.clone()
            };
            out.push_str(",export");
            for field in entity.pk_field_names() {
                out.push(',');
                out.push_str(&label(field));
            }
            out.push('\n');
            let fields: Vec<String> = entity
                .field_names()
                .into_iter()
                .filter(|field| !hidden.as_ref().is_some_and(|hidden| hidden.hidden(field)))
                .map(label)
                .collect();
            out.push_str(&fields.join(","));
            out.push('\n');
            Ok(out)
        })
    }

    fn csv_rows(&self, name: &str, rows: &[crate::entity::FieldMap]) -> Result<String, Error> {
        let iso = self.iso_date_time;
        let hidden = self.hidden_fields(name);
        self.facade.with_entity(name, |entity, _, _| {
            let mut out = String::new();
            let mut fields = entity.field_names();
            fields.retain(|field| !hidden.as_ref().is_some_and(|hidden| hidden.hidden(field)));
            for row in rows {
                for (index, field) in fields.iter().enumerate() {
                    if index > 0 {
                        out.push(',');
                    }
                    // of the custom fields, the ones the user sees
                    let limited = match (&hidden, row.get(*field)) {
                        (Some(hidden), Some(value @ Value::Map(_))) => Some(hidden.limit(field, value.clone())),
                        _ => None,
                    };
                    csv_cell(
                        &mut out,
                        limited.as_ref().or_else(|| row.get(*field)),
                        iso,
                        self.formula_guard,
                    );
                }
                out.push('\n');
            }
            Ok(out)
        })
    }
}

/// The entities of the model that are not views, each after the ones its foreign keys name, so a load of a file in this
/// order finds the related record of nearly every one. Where the keys go in a circle one of them comes too early, and
/// its records wait for the rest (`load_feed/restore.rs`). Otherwise in model order.
fn related_first(model: &EntityModel) -> Vec<String> {
    fn visit(model: &EntityModel, entity: &EntityDefinition, seen: &mut HashSet<String>, names: &mut Vec<String>) {
        if entity.is_view || !seen.insert(entity.full_name.clone()) {
            return;
        }
        let keys = entity
            .relationships
            .iter()
            .filter(|relationship| !relationship.is_auto_reverse && relationship.relationship_type == "one");
        for relationship in keys {
            if let Ok(related) = model.entity(&relationship.related) {
                visit(model, related, seen, names);
            }
        }
        names.push(entity.full_name.clone());
    }
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for entity in model.entities() {
        visit(model, entity, &mut seen, &mut names);
    }
    names
}

fn start_file(kind: DataFileType) -> &'static str {
    match kind {
        DataFileType::Json => "[\n",
        DataFileType::Xml => "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<entity-facade-xml>\n",
        DataFileType::Csv => "",
    }
}

fn end_file(kind: DataFileType) -> &'static str {
    match kind {
        DataFileType::Json => "]\n\n",
        DataFileType::Xml => "</entity-facade-xml>\n\n",
        DataFileType::Csv => "",
    }
}

fn write_text(out: &mut impl Write, text: &str) -> Result<(), Error> {
    out.write_all(text.as_bytes())
        .map_err(|err| Error::new("could not write data").with_source(err))
}

/// Create the new file `path` and write it with `body`. When `body` fails the file is removed, so a failed write
/// leaves no partial file. With `make_parents` the missing parent directories are created first, as Java's zip
/// writes do; a plain file needs its directory there.
fn write_new<T>(
    path: &Path,
    make_parents: bool,
    body: impl FnOnce(&mut BufWriter<File>) -> Result<T, Error>,
) -> Result<T, Error> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| make_parents && !parent.as_os_str().is_empty())
    {
        moqui_lib::private_fs::create_dir_all(parent)
            .map_err(|err| Error::new(format!("could not create {}", parent.display())).with_source(err))?;
    }
    // an export or snapshot holds records and password hashes: this user's alone, whatever the umask (SEC-DAT-06)
    let file = moqui_lib::private_fs::file_options()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|err| Error::new(format!("could not write {}", path.display())).with_source(err))?;
    let mut out = BufWriter::new(file);
    let result = body(&mut out).and_then(|value| {
        out.flush()
            .map_err(|err| Error::new(format!("could not write {}", path.display())).with_source(err))?;
        Ok(value)
    });
    if result.is_err() {
        drop(out);
        if let Err(err) = std::fs::remove_file(path) {
            tracing::warn!(error = %err, path = %path.display(), "could not remove a partly written data file");
        }
    }
    result
}

/// Deflated, stamped now, and zip64 when an entry or the archive passes 4 GiB, as `ZipOutputStream` writes them.
fn entry_options() -> SimpleFileOptions {
    let now = jiff::ZonedDateTime::now().datetime();
    let stamp = (|| {
        DateTime::from_date_and_time(
            u16::try_from(now.year()).ok()?,
            u8::try_from(now.month()).ok()?,
            u8::try_from(now.day()).ok()?,
            u8::try_from(now.hour()).ok()?,
            u8::try_from(now.minute()).ok()?,
            u8::try_from(now.second()).ok()?,
        )
        .ok()
    })()
    .unwrap_or_default();
    SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(stamp)
        .large_file(true)
}

fn zip_error(zip_filename: &str, err: ZipError) -> Error {
    Error::new(format!("could not write zip {zip_filename}")).with_source(err)
}

/// As Java's `EntityDataWriterImpl`, a write that fails is logged and a message error, and nothing is counted for it:
/// recorded by its kind, a fault (a file or a query that failed) unless its kind is a refusal's (MD5-5).
fn write_failed(target: &str, err: &Error) -> u64 {
    tracing::warn!(error = %err, "Error writing data to {target}");
    let kind = crate::error::ErrorKind::of(err);
    (crate::hooks::get().add_failure)(format!("Error writing data to {target}: {}", err.message()), kind);
    0
}

fn add_message(text: String) {
    (crate::hooks::get().add_message)(text);
}

fn add_error(text: impl Into<String>) {
    let text = text.into();
    (crate::hooks::get().add_error)(text);
}

#[cfg(test)]
#[path = "data_writer_tests.rs"]
mod tests;
