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

//! The entity data loader: locations and directories, records and their nested records, and the store of each
//! record in its own transaction.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use base64::engine::DecodePaddingMode;
use base64::Engine;
use moqui_db::json_field;
use moqui_db::model::Relationship;
use moqui_lib::error::Error;
use moqui_lib::node::MNode;
use moqui_lib::object::{convert_checked, is_java_type, to_plain_string, Value};

use super::csv::load_csv_reader;
use super::json::load_json_reader;
use super::restore::SnapshotRows;
use super::xml::{load_xml_reader, load_xml_text};
use super::zip::{load_zip_reader, ZipRoom};
use super::{error_chain, restore, with_load_slot, DataFileService, LoadFailure, LoadOptions, LoadResult};
use crate::entity::facade::EntityFacade;
use crate::entity::fk::fk_scope;
use crate::entity::value::EntityValue;
use crate::entity::{field_rw, FieldMap};
use crate::transaction::TransactionAttribute;

#[derive(Clone)]
pub(super) struct Record {
    pub(super) entity: String,
    pub(super) fields: FieldMap,
    pub(super) children: Vec<Record>,
}

pub(super) struct Shape {
    pub(super) full_name: String,
    /// Each field's type, by the field's name: the one name the entity's values share ([`EntityValue::set`]).
    pub(super) fields: HashMap<Arc<str>, String>,
    /// Shared, as [`Self::fields`]'s names are.
    pub(super) pk_names: Vec<Arc<str>>,
    pub(super) relations: HashMap<String, RelInfo>,
    /// Each field with a dictionary type, in definition order, and that type's Java type.
    java_types: Vec<(String, String)>,
}

impl Shape {
    /// The shared name of field `name`, or a name of its own for one the entity does not have.
    pub(super) fn name(&self, name: &str) -> Arc<str> {
        self.fields
            .get_key_value(name)
            .map_or_else(|| Arc::from(name), |(shared, _)| Arc::clone(shared))
    }
}

pub(super) struct RelInfo {
    pub(super) related: String,
    pub(super) pairs: Vec<(String, String)>,
}

thread_local! {
    /// How many seed or install loads run on this thread ([`seed_load_running`]).
    static SEED_LOADS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Counts a seed or install load on this thread while it lives.
struct SeedLoad;

impl SeedLoad {
    fn enter() -> Self {
        SEED_LOADS.with(|count| count.set(count.get().saturating_add(1)));
        Self
    }
}

impl Drop for SeedLoad {
    fn drop(&mut self) {
        SEED_LOADS.with(|count| count.set(count.get().saturating_sub(1)));
    }
}

/// Whether a seed or install load runs on this thread: [`load_entity_data`] of a location (a component's data files, the
/// CLI's and a deploy's loads) that does not restrict sensitive entities. A load of a request's text, a Tools load and an
/// entity sync's put (which restrict them) are none. The endpoint-change rule (`EndpointSecrets.js`, SEC-TLS-116) lets
/// such a load write an address with its stored secret.
#[must_use]
pub fn seed_load_running() -> bool {
    SEED_LOADS.with(|count| count.get() > 0)
}

/// Load one XML, CSV, JSON, or zip location, or a directory of those files. As Java, `options.components` does not
/// filter a location given here; the callers that gather locations use [`location_in_components`].
pub fn load_entity_data(facade: &EntityFacade, location: &str, options: &LoadOptions) -> Result<LoadResult, Error> {
    // a snapshot's dummies are made by its own load, for what is missing once all of it is in
    let _scope = fk_scope(options.dummy_fks && !options.restore, options.disable_fk_create);
    let _seed = (!options.restrict_sensitive_entities).then(SeedLoad::enter);
    let path = resolve_location(facade, location)?;
    if options.restore && !super::check::checking() {
        return restore::run(facade, location, options, |failures| {
            load_path(facade, location, &path, options, failures)
        });
    }
    let mut failures = Vec::new();
    let records = load_path(facade, location, &path, options, &mut failures)?;
    Ok(LoadResult {
        records,
        failures,
        skipped: Vec::new(),
    })
}

/// Load entity XML text, as `EntityDataLoader.xmlText`. `location` names the text in errors.
pub fn load_entity_xml_text(
    facade: &EntityFacade,
    location: &str,
    text: &str,
    options: &LoadOptions,
) -> Result<LoadResult, Error> {
    let _scope = fk_scope(options.dummy_fks, options.disable_fk_create);
    let records = super::check::at_location(location, || {
        in_file_transaction(facade, options, || load_xml_text(facade, location, text, options))
    })?;
    Ok(LoadResult {
        records,
        ..LoadResult::default()
    })
}

/// CSV (`json` false) or JSON text, as Java's `csvText` and `jsonText`: one transaction, named `label`, and in a
/// check no `-- Checked data` message. Read from memory: the text, which may hold any data, is never written to a
/// file another local user could read (SEC-OUT-89).
pub fn load_entity_text(
    facade: &EntityFacade,
    label: &str,
    text: &str,
    json: bool,
    options: &LoadOptions,
) -> Result<LoadResult, Error> {
    let _scope = fk_scope(options.dummy_fks, options.disable_fk_create);
    let records = super::check::at_location(label, || {
        in_file_transaction(facade, options, || {
            if json {
                load_json_reader(facade, label, text.as_bytes(), options)
            } else {
                load_csv_reader(facade, label, text.as_bytes(), options)
            }
        })
    })?;
    Ok(LoadResult {
        records,
        ..LoadResult::default()
    })
}

fn load_path(
    facade: &EntityFacade,
    location: &str,
    path: &Path,
    options: &LoadOptions,
    failures: &mut Vec<LoadFailure>,
) -> Result<u64, Error> {
    if moqui_lib::vfs::is_dir(path) {
        return load_directory(facade, path, options, failures);
    }
    super::check::check_file(location, options, || {
        in_file_transaction(facade, options, || load_file(facade, location, path, options))
    })
}

/// Java's `loadSingleFile`: one file (or text) in one transaction, 600 seconds unless the load names another timeout.
/// A record that fails rolls back the whole file, and the load reports it; inside a caller's transaction the file
/// joins it.
pub(super) fn in_file_transaction(
    facade: &EntityFacade,
    options: &LoadOptions,
    body: impl FnOnce() -> Result<u64, Error>,
) -> Result<u64, Error> {
    // a snapshot's load begins its own transactions, a batch of records each
    if super::check::checking() || restore::restoring() {
        return body();
    }
    let timeout = options.timeout.unwrap_or(FILE_TIMEOUT);
    let tx = facade.default_transactions()?;
    tx.run(TransactionAttribute::UseOrBegin, Some(timeout), || {
        // The file's writes go without waiting for their results, unless the load waits for each ...
        let _pipeline = (!options.wait_each_write).then(crate::entity::exec::PipelineWrites::enter);
        let loaded = body()?;
        // ... which are all in before the file's transaction ends, or the caller's goes on: a failure fails the file.
        tx.finish_deferred()?;
        Ok(loaded)
    })
}

/// Java's `EntityDataLoaderImpl.transactionTimeout` default.
pub(super) const FILE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(600);

fn load_file(facade: &EntityFacade, location: &str, path: &Path, options: &LoadOptions) -> Result<u64, Error> {
    match extension(path).as_str() {
        "xml" => {
            let file = read_data(path, location)?;
            load_xml_reader(facade, location, BufReader::new(file), options)
        }
        "csv" => {
            let file = read_data(path, location)?;
            load_csv_reader(facade, location, file, options)
        }
        "json" => {
            let file = read_data(path, location)?;
            load_json_reader(facade, location, BufReader::new(file), options)
        }
        "zip" => {
            let file = open_data(path, location)?;
            load_zip_reader(
                facade,
                location,
                BufReader::new(file),
                options,
                0,
                &mut ZipRoom::default(),
            )
        }
        _ => Err(Error::new(format!("unsupported data file {location}"))),
    }
}

/// Each file of the directory, by name. As in Java's `loadAllData`, a file that fails is logged and the load goes
/// on with the next file; the failure is added to `failures` with its reason.
fn load_directory(
    facade: &EntityFacade,
    path: &Path,
    options: &LoadOptions,
    failures: &mut Vec<LoadFailure>,
) -> Result<u64, Error> {
    let mut names = Vec::new();
    // with the files built into the binary that are not on disk (moqui_lib::vfs)
    let read = moqui_lib::vfs::read_dir(path)
        .map_err(|err| Error::new(format!("could not read {}", path.display())).with_source(err))?;
    for entry in read {
        let child = entry.path();
        if entry.is_file() && is_data_file(&child) {
            names.push(child);
        }
    }
    names.sort();
    let mut total = 0_u64;
    for child in names {
        let location = child.display().to_string();
        match load_path(facade, &location, &child, options, failures) {
            Ok(records) => total = total.saturating_add(records),
            Err(err) => {
                let reason = error_chain(&err);
                tracing::error!("Skipping to next file after error loading {location}: {reason}");
                failures.push(LoadFailure {
                    location,
                    reason,
                    records: 0,
                });
            }
        }
    }
    Ok(total)
}

pub(super) enum Top {
    Record(Record),
    Service(DataFileService),
}

pub(super) fn parse_top(facade: &EntityFacade, location: &str, node: &MNode) -> Result<Option<Top>, Error> {
    let key = element_key(&node.name());
    if entity_defined(facade, &key) {
        Ok(Some(Top::Record(parse_record(facade, &key, node)?)))
    } else if let Some(name) = data_service_name(&key) {
        Ok(Some(Top::Service(DataFileService {
            name,
            location: location.to_string(),
            parameters: service_parameters(node),
        })))
    } else {
        let failures = (crate::hooks::get().registration_failures)(&key);
        if failures.is_empty() {
            Err(Error::new(format!(
                "{location} element {} is not an entity or a service",
                node.name()
            )))
        } else {
            Err(Error::new(format!(
                "{location} element {} is a service that did not register: {}",
                node.name(),
                failures.join("; ")
            )))
        }
    }
}

/// The service a data file names, as Java's `isServiceDefined` takes it, or a `verb#noun` entity-auto name.
pub(super) fn data_service_name(name: &str) -> Option<String> {
    (crate::hooks::get().defined_service_name)(name).or_else(|| name.contains('#').then(|| name.to_string()))
}

/// A top-level element read without a node: one with no child elements ([`MNode::parse_flat`]), the usual record of a
/// data file. `None` for any other, which [`parse_top`] reads from its node.
pub(super) fn parse_flat_top(facade: &EntityFacade, location: &str, text: &str) -> Result<Option<Top>, Error> {
    let Some(element) = MNode::parse_flat(location, text)? else {
        return Ok(None);
    };
    let key = element_key(element.name);
    if !entity_defined(facade, &key) {
        return Ok(None);
    }
    let shape = shape_of(facade, &key)?;
    let mut fields = BTreeMap::new();
    for (name, value) in element.attributes {
        add_attribute(&shape, &mut fields, name, value);
    }
    Ok(Some(Top::Record(Record {
        entity: shape.full_name.clone(),
        fields,
        children: Vec::new(),
    })))
}

/// An attribute of a record element, as its field's value. Java puts an empty attribute as null, so a store clears
/// the column.
fn add_attribute(shape: &Shape, fields: &mut FieldMap, name: &str, value: Cow<'_, str>) {
    let Some(field_type) = shape.fields.get(name) else {
        tracing::warn!(entity = %shape.full_name, field = %name, "attribute is not a field");
        return;
    };
    let value = if value.is_empty() {
        Value::Null
    } else if field_type == "binary-very-long" {
        Value::Bytes(decode_binary(&value))
    } else {
        Value::String(value.into_owned())
    };
    fields.insert(shape.name(name), value);
}

pub(super) fn parse_record(facade: &EntityFacade, entity_name: &str, node: &MNode) -> Result<Record, Error> {
    parse_record_in(facade, entity_name, node, &BTreeMap::new())
}

fn parse_record_in(
    facade: &EntityFacade,
    entity_name: &str,
    node: &MNode,
    ancestor: &FieldMap,
) -> Result<Record, Error> {
    let shape = shape_of(facade, entity_name)?;
    let mut fields = BTreeMap::new();
    node.for_each_attribute(|name, value| add_attribute(&shape, &mut fields, name, Cow::Borrowed(value)));
    let mut pending = Vec::new();
    for child in node.child_iter() {
        let key = element_key(&child.name());
        if shape.fields.contains_key(key.as_str()) {
            // The text as written, whitespace included, as Java's SAX handler reads it (the XML reader parses raw).
            if let Some(text) = child.text().filter(|text| !text.is_empty()) {
                let field_type = shape.fields.get(key.as_str()).map(String::as_str).unwrap_or("");
                fields.insert(shape.name(&key), field_text(field_type, &text));
            }
        } else {
            pending.push(child);
        }
    }
    // Field elements are in `fields` before nested records, so a later element still supplies a primary key.
    let shared = shared_pks(&shape, &fields, ancestor);
    let mut children = Vec::new();
    for child in pending {
        let key = element_key(&child.name());
        if let Some(rel) = shape.relations.get(&key) {
            let mut nested = parse_record_in(facade, &rel.related, &child, &shared)?;
            apply_key_pairs(&fields, rel, &mut nested.fields);
            inherit_pk_fields(facade, &nested.entity, &shared, &mut nested.fields)?;
            children.push(nested);
        } else if entity_defined(facade, &key) {
            let mut nested = parse_record_in(facade, &key, &child, &shared)?;
            inherit_pk_fields(facade, &nested.entity, &shared, &mut nested.fields)?;
            children.push(nested);
        } else {
            tracing::warn!(entity = %shape.full_name, element = %key, "element is not a field or relationship");
        }
    }
    Ok(Record {
        entity: shape.full_name.clone(),
        fields,
        children,
    })
}

fn service_parameters(node: &MNode) -> BTreeMap<String, String> {
    let mut parameters = BTreeMap::new();
    for (name, value) in node.attributes() {
        if !value.is_empty() {
            parameters.insert(name, value);
        }
    }
    for child in node.child_iter() {
        if let Some(text) = child.text().filter(|text| !text.is_empty()) {
            parameters.insert(element_key(&child.name()), text);
        }
    }
    parameters
}

fn field_text(field_type: &str, text: &str) -> Value {
    if field_type == "binary-very-long" {
        Value::Bytes(decode_binary(text))
    } else {
        Value::string(text)
    }
}

/// A `binary-very-long` value: Base64, or the UTF-8 bytes of text that is not, as Java's XML reader. The text is
/// trimmed first, so Base64 laid out on lines of its own still decodes, where Java's strict decoder takes it as text.
pub(super) fn decode_binary(text: &str) -> Vec<u8> {
    decode_base64(text.trim()).unwrap_or_else(|| text.as_bytes().to_vec())
}

/// Java's `Base64.getDecoder()`: the standard alphabet, with the padding optional.
pub(super) fn decode_base64(text: &str) -> Option<Vec<u8>> {
    const JAVA_BASE64: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new().with_decode_padding_mode(DecodePaddingMode::Indifferent),
    );
    JAVA_BASE64.decode(text).ok()
}

pub(super) fn apply_key_pairs(parent: &FieldMap, rel: &RelInfo, child: &mut FieldMap) {
    for (source, target) in &rel.pairs {
        if child.get(target.as_str()).is_some_and(|value| !value.is_null()) {
            continue;
        }
        if let Some(value) = parent.get(source.as_str()) {
            child.insert(Arc::from(target.as_str()), value.clone());
        }
    }
}

/// This record's primary keys, then ancestor keys whose names are not already there.
pub(super) fn shared_pks(shape: &Shape, fields: &FieldMap, ancestor: &FieldMap) -> FieldMap {
    let mut shared = BTreeMap::new();
    for name in &shape.pk_names {
        if let Some(value) = fields.get(&**name).filter(|value| !value.is_null()) {
            shared.insert(name.clone(), value.clone());
        }
    }
    for (name, value) in ancestor {
        if !value.is_null() {
            shared.entry(name.clone()).or_insert_with(|| value.clone());
        }
    }
    shared
}

/// Copy primary-key values the child did not set. A key-map value already in `fields` stays.
pub(super) fn inherit_pk_fields(
    facade: &EntityFacade,
    entity_name: &str,
    source: &FieldMap,
    fields: &mut FieldMap,
) -> Result<(), Error> {
    if source.is_empty() {
        return Ok(());
    }
    let shape = shape_of(facade, entity_name)?;
    for (name, value) in source {
        if value.is_null() || !shape.fields.contains_key(name) || fields.get(name).is_some_and(|held| !held.is_null()) {
            continue;
        }
        fields.insert(name.clone(), value.clone());
    }
    Ok(())
}

pub(super) fn store_record(facade: &EntityFacade, options: &LoadOptions, record: Record) -> Result<u64, Error> {
    // before a check or a list too: a check answers the stored values of the record the data names
    // (plans/archive/Security-Review-Medium.md SEC-TLS-84); a survey answers no record
    if options.restrict_sensitive_entities && !super::check::surveying(|_| {}) {
        refuse_restricted(facade, &record, options)?;
    }
    if super::check::checking() {
        return super::check::check_record(facade, &record, options);
    }
    if restore::restoring() {
        restore::take(facade, options, record, false);
        return Ok(0);
    }
    // Inside an outer transaction a failed record marks it rollback-only and gives back its join, so the
    // owner's rollback still ends the frame.
    facade
        .transactions_for(&record.entity)?
        .run(TransactionAttribute::UseOrBegin, options.timeout, || {
            write_tree(facade, options, record, &BTreeMap::new(), None)
        })
}

/// Refuses the record when it or any nested record, by relationship name, short alias, or entity name, resolves to
/// a restricted entity ([`is_restricted_entity`]) or sets a password field. Checked before anything of the tree is
/// written; what depends on a record's key is asked as it is written ([`refuse_account_identity`]).
fn refuse_restricted(facade: &EntityFacade, record: &Record, options: &LoadOptions) -> Result<(), Error> {
    let full_name = canonical_name(facade, &record.entity).unwrap_or_else(|_| record.entity.clone());
    if is_restricted_entity(facade, &full_name)
        || (options.from_sync_partner && crate::entity::sensitive::is_replica_refused(facade, &full_name))
    {
        return Err(Error::new(format!(
            "Entity {full_name} is not allowed in this data load"
        )));
    }
    // the password fields are not taken on a generic write: a load would set any user's password hash
    // (plans/archive/Security-Review-Low.md SEC-DAT-08, through put#EntitySyncData). An empty one is taken where the
    // account has none (`refuse_account_identity`). A check does not compare them
    if !super::check::comparing()
        && crate::entity::sensitive::is_user_account_entity(&full_name)
        && crate::entity::sensitive::USER_ACCOUNT_SECRET_FIELDS
            .iter()
            .any(|field| {
                record
                    .fields
                    .get(*field)
                    .is_some_and(|value| !moqui_lib::object::is_empty(value))
            })
    {
        return Err(Error::new(format!(
            "The password fields of {full_name} are not allowed in this data load"
        )));
    }
    for child in &record.children {
        refuse_restricted(facade, child, options)?;
    }
    Ok(())
}

thread_local! {
    static KEPT_ACCOUNTS: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The accounts that kept identity fields of their own in this thread's loads since the last call
/// ([`LoadOptions::keep_account_identity`]).
#[must_use]
pub fn take_kept_accounts() -> Vec<String> {
    KEPT_ACCOUNTS.with(std::cell::RefCell::take)
}

/// Refuses a `UserAccount` record that sets an identity field to a value other than the stored one, or empties a password
/// field that has one, when the account it names is there. `fields` are the record's as it is written, its key filled from
/// the records it is in and from the load's defaults: one that still names no account is a new one, and so is one of which nothing but the key is known
/// ([`is_unnamed_account`]). With [`LoadOptions::keep_account_identity`] the record loses these fields instead, so the
/// account keeps its own; with [`LoadOptions::take_account_identity`] only the password fields are the account's to keep.
pub(super) fn refuse_account_identity(
    facade: &EntityFacade,
    options: &LoadOptions,
    full_name: &str,
    fields: &mut FieldMap,
) -> Result<(), Error> {
    use crate::entity::sensitive::{USER_ACCOUNT_IDENTITY_FIELDS, USER_ACCOUNT_SECRET_FIELDS};
    if !options.restrict_sensitive_entities || !crate::entity::sensitive::is_user_account_entity(full_name) {
        return Ok(());
    }
    let identity = USER_ACCOUNT_IDENTITY_FIELDS
        .iter()
        .filter(|_| !options.take_account_identity);
    // a load that only creates writes nothing of an account that is there
    let secret = USER_ACCOUNT_SECRET_FIELDS.iter().filter(|_| !options.only_create);
    let set: Vec<&'static str> = identity
        .chain(secret)
        .copied()
        .filter(|field| fields.contains_key(*field))
        .collect();
    let user_id = fields.get("userId").map(to_plain_string).unwrap_or_default();
    if set.is_empty() || user_id.is_empty() {
        return Ok(());
    }
    let stored = facade
        .find(full_name)?
        .eq("userId", Value::string(&user_id))
        .use_cache(false)
        .disable_authz()
        .one()?;
    let Some(stored) = stored.filter(|stored| !is_unnamed_account(stored)) else {
        return Ok(());
    };
    let changed = set
        .iter()
        .find(|field| !crate::entity::sensitive::same_account_value(fields.get(**field), stored.get(field)));
    if !options.keep_account_identity {
        return match changed {
            Some(field) => Err(Error::new(format!(
                "The {field} of an existing {full_name} is not allowed in this data load"
            ))),
            None => Ok(()),
        };
    }
    if changed.is_some() {
        KEPT_ACCOUNTS.with(|kept| kept.borrow_mut().push(user_id));
    }
    fields.retain(|name, _| !set.contains(&&**name));
    Ok(())
}

/// Whether a stored account has nothing it could sign in with or be known by, and was not closed: the row a load makes for
/// an account that another record names before the account's own record comes ([`crate::entity::fk`]).
fn is_unnamed_account(stored: &EntityValue) -> bool {
    let empty = |field: &str| stored.get(field).is_none_or(moqui_lib::object::is_empty);
    [
        "username",
        "canonicalUsername",
        "emailAddress",
        "externalUserId",
        "publicKey",
        "currentPassword",
        "partyId",
        "terminateDate",
    ]
    .iter()
    .all(|field| empty(field))
        && stored.get("disabled").map(to_plain_string).as_deref() != Some("Y")
}

/// Whether no generic write takes the entity of this name, or of the noun of a `verb#noun` service name
/// ([`crate::entity::sensitive::is_write_refused`]): a load writes.
pub fn is_restricted_entity(facade: &EntityFacade, entity_name: &str) -> bool {
    let noun = entity_name.rsplit('#').next().unwrap_or(entity_name);
    crate::entity::sensitive::is_write_refused(facade, noun)
}

/// Write a record and the ones nested in it, by the rules of a snapshot's import when `snapshot` is given
/// ([`restore::write_apart`]).
fn write_tree(
    facade: &EntityFacade,
    options: &LoadOptions,
    record: Record,
    ancestor: &FieldMap,
    snapshot: Option<SnapshotRows>,
) -> Result<u64, Error> {
    let Record {
        entity,
        mut fields,
        children,
    } = record;
    let shape = shape_of(facade, &entity)?;
    unknown_transaction(&shape, &mut fields);
    inherit_pk_fields(facade, &entity, ancestor, &mut fields)?;
    let prepared = prepare_fields(facade, &shape, &mut fields, options.only_create);
    if snapshot.is_some() {
        // named here too, as this one may be nested in the record that is left out for it
        prepared
            .map_err(|err| Error::new(format!("Could not store {}", record_label(&shape, &fields))).with_source(err))?;
    } else {
        prepared?;
    }
    // `prepare_fields` may have assigned a sequenced primary key. Children need that value.
    let shared = shared_pks(&shape, &fields, ancestor);
    let partial = options.only_create && !pk_complete(&shape, &fields);
    if partial {
        tracing::info!(entity = %entity, "onlyCreate skipped a partial primary key");
    }
    let exists = !partial && options.only_create && row_exists(facade, &shape, &fields)?;
    let mut total = 0_u64;
    if !partial && !exists {
        refuse_account_identity(facade, options, &shape.full_name, &mut fields)?;
        // The record a write that fails names: the data may hold many of the entity (TOOL-UI-005).
        let label = record_label(&shape, &fields);
        check_keyring_row(facade, &shape.full_name, &fields)?;
        let apart = snapshot.and_then(|rows| restore::write_apart(facade, rows, &shape.full_name, &fields));
        let written = if let Some(written) = apart {
            written
        } else {
            keyring_apart(facade, &shape.full_name, || {
                if options.only_create {
                    value_from(facade, &entity, &fields).and_then(|value| value.create(facade))
                } else if facade.upsert_fits(&entity, &fields)? {
                    // One statement whether or not the row is there, which a pipelined load does not wait for.
                    write_upsert(facade, &entity, fields)
                } else if options.dummy_fks {
                    value_from(facade, &entity, &fields).and_then(|value| value.create_or_update(facade))
                } else {
                    // Java's plain-map loader (XML and JSON records) uses the entity-auto store path, including status
                    // checks. CSV rows go through `store_value` instead.
                    (crate::hooks::get().store_entity)(facade, &entity, &crate::entity::string_map(&fields)).map(drop)
                }
            })
        };
        // shown as "Could not store {label}: " and the error, whose display has its sources
        written.map_err(|err| Error::new(format!("Could not store {label}")).with_source(err))?;
        after_keyring_row(facade, &shape.full_name);
        total = 1;
    }
    for child in children {
        total = total.saturating_add(write_tree(facade, options, child, &shared, snapshot)?);
    }
    Ok(total)
}

/// An audit log row in the data is of a transaction of its source, not the load's: with none named it is null, so the
/// create does not name the load's.
fn unknown_transaction(shape: &Shape, fields: &mut FieldMap) {
    if shape.full_name == field_rw::AUDIT_ENTITY && !fields.contains_key(field_rw::AUDIT_TRANSACTION) {
        fields.insert(Arc::from(field_rw::AUDIT_TRANSACTION), Value::Null);
    }
}

/// A record as a load's error names it, its entity and primary key: `moqui.basic.Enumeration [enumId=X]`.
pub(super) fn record_label(shape: &Shape, fields: &FieldMap) -> String {
    format!("{} {}", shape.full_name, key_label(shape, fields))
}

/// A record's primary key as an error names it: `[enumId=X]`.
fn key_label(shape: &Shape, fields: &FieldMap) -> String {
    let key: Vec<String> = shape
        .pk_names
        .iter()
        .map(|name| format!("{name}={}", fields.get(name).map(to_plain_string).unwrap_or_default()))
        .collect();
    format!("[{}]", key.join(", "))
}

/// A CSV row, as Java's `handleValue`: its primary key is complete ([`complete_csv_pk`]), and it is created when
/// missing (`onlyCreate`), stored with one upsert where that fits ([`EntityFacade::upsert_fits`]), or else
/// `createOrUpdate`d. There is no entity-auto `fromDate` default, secondary sequence or status-flow check, which
/// Java's CSV path does not run either.
pub(super) fn store_value(facade: &EntityFacade, options: &LoadOptions, record: Record) -> Result<u64, Error> {
    if options.restrict_sensitive_entities {
        refuse_restricted(facade, &record, options)?;
    }
    if super::check::checking() {
        return super::check::check_record(facade, &record, options);
    }
    if restore::restoring() {
        restore::take(facade, options, record, true);
        return Ok(0);
    }
    facade
        .transactions_for(&record.entity)?
        .run(TransactionAttribute::UseOrBegin, options.timeout, || {
            write_row(facade, options, record, None)
        })
}

/// [`store_value`]'s write, in the transaction there is.
fn write_row(
    facade: &EntityFacade,
    options: &LoadOptions,
    record: Record,
    snapshot: Option<SnapshotRows>,
) -> Result<u64, Error> {
    let Record { entity, mut fields, .. } = record;
    let entity = entity.as_str();
    unknown_transaction(&*shape_of(facade, entity)?, &mut fields);
    refuse_account_identity(facade, options, &shape_of(facade, entity)?.full_name, &mut fields)?;
    check_keyring_row(facade, entity, &fields)?;
    if let Some(written) = snapshot.and_then(|rows| restore::write_apart(facade, rows, entity, &fields)) {
        written?;
    } else {
        keyring_apart(facade, entity, || {
            if options.only_create {
                if row_exists(facade, &*shape_of(facade, entity)?, &fields)? {
                    return Ok(());
                }
                value_from(facade, entity, &fields)?.create(facade)
            } else if facade.upsert_fits(entity, &fields)? {
                write_upsert(facade, entity, fields)
            } else {
                value_from(facade, entity, &fields)?.create_or_update(facade)
            }
        })?;
    }
    after_keyring_row(facade, entity);
    Ok(1)
}

/// Write a record in the transaction there is, as [`store_value`] does a CSV row, or as [`store_record`] any other, by
/// the rules of a snapshot's import when `snapshot` is given.
pub(super) fn write_record(
    facade: &EntityFacade,
    options: &LoadOptions,
    record: Record,
    csv: bool,
    snapshot: Option<SnapshotRows>,
) -> Result<u64, Error> {
    if csv {
        write_row(facade, options, record, snapshot)
    } else {
        write_tree(facade, options, record, &BTreeMap::new(), snapshot)
    }
}

/// A record's primary key, as [`record_label`] gives it after the entity's name.
pub(super) fn record_name(facade: &EntityFacade, record: &Record) -> String {
    shape_of(facade, &record.entity).map_or_else(|_| String::new(), |shape| key_label(&shape, &record.fields))
}

fn is_keyring(entity_name: &str) -> bool {
    entity_name == crate::entity::data_writer::KEYRING_ENTITY || entity_name == "SecretKeyring"
}

/// Refuses a keyring row that does not open under this server's seal: one of another instance's keyring, which has the
/// ids of this one's, so its rows would take the place of the keys this database's encrypted values are under.
fn check_keyring_row(facade: &EntityFacade, entity_name: &str, fields: &FieldMap) -> Result<(), Error> {
    if !is_keyring(entity_name) {
        return Ok(());
    }
    facade.check_key_row(&value_from(facade, entity_name, fields)?)
}

/// Run the write of a record, a keyring row's in a transaction of its own: the keys are read outside the load's
/// transaction, and `seal.json` records a key as soon as it is read, so its row may not go with a load that fails later.
fn keyring_apart(
    facade: &EntityFacade,
    entity_name: &str,
    write: impl FnOnce() -> Result<(), Error>,
) -> Result<(), Error> {
    if !is_keyring(entity_name) {
        return write();
    }
    facade
        .transactions_for(entity_name)?
        .run(TransactionAttribute::ForceNew, None, write)
}

/// A keyring row a load wrote (a restored backup carries them first) is read at the next field key use: the facade's
/// keys held from before the row came in are dropped, so a value written under that key opens
/// (plans/archive/Sealed-Secrets.md §3.10).
fn after_keyring_row(facade: &EntityFacade, entity_name: &str) {
    if is_keyring(entity_name) {
        facade.clear_field_keys();
    }
}

/// Java's CSV primary-key check: with the fields converted to their types, a missing key of a one-field primary key
/// is sequenced, and a missing key of a longer one is an error.
pub(super) fn complete_csv_pk(facade: &EntityFacade, entity_name: &str, fields: &mut FieldMap) -> Result<(), Error> {
    convert_fields(facade, entity_name, fields)?;
    let shape = shape_of(facade, entity_name)?;
    if pk_complete(&shape, fields) {
        return Ok(());
    }
    let pk_names = &shape.pk_names;
    let [pk_name] = pk_names.as_slice() else {
        let given: Vec<String> = pk_names
            .iter()
            .map(|name| {
                let value = fields.get(&**name).map_or_else(|| "null".to_string(), to_plain_string);
                format!("{name}={value}")
            })
            .collect();
        return Err(Error::new(format!(
            "Cannot process value with incomplete primary key for [{entity_name}] with more than 1 primary key field: [{}]",
            given.join(", ")
        )));
    };
    let mut value = value_from(facade, entity_name, fields)?;
    value.set_sequenced_id_primary(facade)?;
    if let Some(value) = value.get(pk_name).cloned() {
        fields.insert(pk_name.clone(), value);
    }
    Ok(())
}

fn prepare_fields(facade: &EntityFacade, shape: &Shape, fields: &mut FieldMap, only_create: bool) -> Result<(), Error> {
    convert_with(shape, fields)?;
    let names = &shape.pk_names;
    // `EntityAutoServiceRunner.storeEntity`, which Java's loader uses for nested records: a primary key
    // `fromDate` that is not given is now.
    let from_date_pk = names.iter().any(|name| &**name == "fromDate");
    if from_date_pk && !only_create && fields.get("fromDate").is_none_or(Value::is_null) {
        // `ec.user.nowTimestamp`, so it follows the effective time.
        fields.insert(shape.name("fromDate"), crate::hooks::now_effective_value());
    }
    let absent = |name: &Arc<str>| fields.get(&**name).is_none_or(Value::is_null);
    let missing = names.iter().any(absent);
    // Every key but the last given: the last is a secondary sequence (`setSequencedIdSecondary`).
    let only_last = names
        .split_last()
        .is_some_and(|(last, before)| !before.is_empty() && absent(last) && before.iter().all(|name| !absent(name)));
    let single = names.len() == 1;
    if only_last && !only_create {
        let mut value = value_from(facade, &shape.full_name, fields)?;
        value.set_sequenced_id_secondary(facade)?;
        if let Some(pk_name) = names.last() {
            if let Some(value) = value.get(pk_name).cloned() {
                fields.insert(pk_name.clone(), value);
            }
        }
    }
    if missing && single && !only_create {
        let mut value = value_from(facade, &shape.full_name, fields)?;
        value.set_sequenced_id_primary(facade)?;
        if let Some(pk_name) = names.first() {
            if let Some(value) = value.get(pk_name).cloned() {
                fields.insert(pk_name.clone(), value);
            }
        }
    }
    Ok(())
}

/// Each field's text as its type, as Java's `FieldInfo.convertFromString`. Text the type does not take fails the
/// record, as Java's validation error (XML, JSON) or exception (CSV) does.
pub(super) fn convert_fields(facade: &EntityFacade, entity_name: &str, fields: &mut FieldMap) -> Result<(), Error> {
    convert_with(&*shape_of(facade, entity_name)?, fields)
}

/// Convert each of `fields` that is not of its field's type from its text, as a data file's values are: what an ETL
/// mapping does to a row for an entity target (plans/archive/Tools-Database.md §10.3), so a type error is the row's.
///
/// # Errors
///
/// Returns an error for an unknown entity, or naming the first value that is not valid for its field's type.
pub fn convert_entity_fields(facade: &EntityFacade, entity_name: &str, fields: &mut FieldMap) -> Result<(), Error> {
    convert_fields(facade, entity_name, fields)
}

fn convert_with(shape: &Shape, fields: &mut FieldMap) -> Result<(), Error> {
    for (name, java) in &shape.java_types {
        let Some(value) = fields.get_mut(name.as_str()).filter(|value| !value.is_null()) else {
            continue;
        };
        if java == json_field::JSON_JAVA_TYPE {
            *value = json_field::document(name, value)
                .map_err(|err| Error::new(format!("{} of {}", err.message(), shape.full_name)))?;
            continue;
        }
        // Already of the type, so `convert_text` would copy it, unless it is the text `null`.
        if is_java_type(value, java) && !matches!(value, Value::String(text) if text == "null") {
            continue;
        }
        let converted = convert_text(value, java).ok_or_else(|| {
            Error::new(format!(
                "The value [{}] is not valid for type {java} for field {}.{name}",
                to_plain_string(value),
                shape.full_name,
            ))
        })?;
        *value = converted;
    }
    Ok(())
}

/// One value as `java_type`, or `None` when it is not of that type. A timestamp without an offset is in the session
/// time zone, as Java's `convertFromString` reads it through `ec.l10n.parseTimestamp`: the loading user's, else the
/// server's (a load at start or `moqui load` has no user).
fn convert_text(value: &Value, java_type: &str) -> Option<Value> {
    if let Value::String(text) = value {
        // `convertFromString` reads the text `null` as null, for any type.
        if text == "null" {
            return Some(Value::Null);
        }
        // `Boolean.valueOf`: only `true`, in any case, is true.
        if matches!(java_type.rsplit('.').next(), Some("Boolean" | "boolean")) {
            return Some(Value::Bool(text.eq_ignore_ascii_case("true")));
        }
    }
    if let Some(converted) = crate::hooks::convert_checked(value, java_type) {
        return Some(converted);
    }
    // Java parses number text with the locale (`L10nFacade.parseNumber`) to a BigDecimal and takes the type's value
    // of that, so `118,500` is 118500 and `1800.0` is 1800 for a Long.
    match value {
        Value::String(text) if crate::hooks::is_number_type(java_type) => {
            let decimal = convert_checked(&Value::String(text.replace(',', "")), "BigDecimal")?;
            convert_checked(&decimal, java_type)
        }
        _ => None,
    }
}

fn pk_complete(shape: &Shape, fields: &FieldMap) -> bool {
    shape
        .pk_names
        .iter()
        .all(|name| fields.get(&**name).is_some_and(|value| !value.is_null()))
}

fn row_exists(facade: &EntityFacade, shape: &Shape, fields: &FieldMap) -> Result<bool, Error> {
    let mut find = facade.find(&shape.full_name)?;
    for name in &shape.pk_names {
        let value = fields
            .get(&**name)
            .filter(|value| !value.is_null())
            .cloned()
            .ok_or_else(|| Error::new(format!("primary key {name} is required on {}", shape.full_name)))?;
        find = find.eq(name, value);
    }
    Ok(find.one()?.is_some())
}

/// The record's fields keep the names they share with the entity's values.
fn write_upsert(facade: &EntityFacade, entity_name: &str, fields: FieldMap) -> Result<(), Error> {
    facade.upsert_record(entity_name, fields)
}

/// A record's encrypted field given as `v2` text (a full backup or a sync partner's replica carries its stored
/// ciphertext, plans/archive/Sealed-Secrets.md §3.10) is checked by the write itself, on every load path: kept as stored when it
/// opens under this keyring for this row, refused, naming the field, when it does not (`field_rw::encrypt_fields`).
pub(super) fn value_from(facade: &EntityFacade, entity_name: &str, fields: &FieldMap) -> Result<EntityValue, Error> {
    let mut value = EntityValue::make(facade, entity_name)?;
    for (name, field) in fields {
        value.set(name, field.clone());
    }
    Ok(value)
}

pub(super) fn call_data_file_service(
    facade: &EntityFacade,
    options: &LoadOptions,
    service: DataFileService,
) -> Result<(), Error> {
    if super::check::checking() {
        super::check::skip_service(&service);
        return Ok(());
    }
    if restore::restoring() {
        restore::refuse_service(&service.name);
        return Ok(());
    }
    // A restricted load takes records only: a service element could write anything.
    if options.restrict_sensitive_entities {
        tracing::warn!(
            "Refusing service {} from {}: restricted data loads take records only",
            service.name,
            service.location
        );
        return Err(Error::new(format!(
            "Service {} is not allowed in this data load",
            service.name
        )));
    }
    // As Java's `handleService`: a create-only load calls no service.
    if options.only_create {
        tracing::info!(
            "Not calling service {} from {}, running with only insert",
            service.name,
            service.location
        );
        return Ok(());
    }
    with_load_slot(facade, |slot| super::keep_service(&mut slot.services, &service));
    (crate::hooks::get().run_data_file_service)(facade, &service)
}

/// Java `defaultValues` on a top-level record: each default the record does not set, for a field of its entity. A
/// field the record sets empty (null) stays null, as Java puts the record's values over the defaults.
pub(super) fn apply_default_values(facade: &EntityFacade, options: &LoadOptions, record: &mut Record) {
    if options.default_values.is_empty() {
        return;
    }
    let Ok(shape) = shape_of(facade, &record.entity) else {
        return;
    };
    for (name, text) in &options.default_values {
        if shape.fields.contains_key(name.as_str()) && !record.fields.contains_key(name.as_str()) {
            record.fields.insert(shape.name(name), Value::string(text));
        }
    }
}

/// Java `defaultValues` on a data-file service call: each default the element does not set.
pub(super) fn apply_default_parameters(options: &LoadOptions, service: &mut DataFileService) {
    for (name, text) in &options.default_values {
        service.parameters.entry(name.clone()).or_insert_with(|| text.clone());
    }
}

type Shapes = crate::entity::ByDefinition<Arc<Shape>>;

/// Read once per entity name: every record of a file asks.
pub(super) fn shape_of(facade: &EntityFacade, entity_name: &str) -> Result<Arc<Shape>, Error> {
    let generation = crate::entity::definition_generation(facade);
    if let Some(shape) = facade.with_slot_read(Shapes::default, |shapes| shapes.get(entity_name, generation)) {
        return Ok(shape);
    }
    let shape = Arc::new(read_shape(facade, entity_name)?);
    facade.with_slot(Shapes::default, |shapes| {
        shapes.insert(entity_name, generation, Arc::clone(&shape))
    });
    Ok(shape)
}

fn read_shape(facade: &EntityFacade, entity_name: &str) -> Result<Shape, Error> {
    facade.with_entity(entity_name, |entity, dialect, model| {
        // The names a value of the entity shares, so a record's fields and the value written share them too.
        let shared = (!entity.is_view)
            .then(|| crate::entity::sql_cache::read_shape(facade, entity, dialect))
            .transpose()?;
        let mut fields = HashMap::new();
        for field in &entity.fields {
            let name = shared
                .as_ref()
                .and_then(|shape| {
                    let at = shape
                        .names
                        .binary_search_by(|name| (**name).cmp(field.name.as_str()))
                        .ok()?;
                    Some(Arc::clone(&shape.names[at]))
                })
                .unwrap_or_else(|| Arc::from(field.name.as_str()));
            fields.insert(name, field.field_type.clone());
        }
        let mut relations = HashMap::new();
        for relationship in &entity.relationships {
            let related = model
                .entity(&relationship.related)
                .map(|related| related.full_name.clone())
                .unwrap_or_else(|_| relationship.related.clone());
            let info = RelInfo {
                related,
                pairs: key_pairs(relationship),
            };
            for key in relation_keys(relationship) {
                relations.entry(key).or_insert_with(|| RelInfo {
                    related: info.related.clone(),
                    pairs: info.pairs.clone(),
                });
            }
        }
        let pk_names = entity
            .pk_field_names()
            .into_iter()
            .map(|name| {
                fields
                    .get_key_value(name)
                    .map_or_else(|| Arc::from(name), |(shared, _)| Arc::clone(shared))
            })
            .collect();
        let java_types = entity
            .fields
            .iter()
            .filter_map(|field| {
                let java = model.dictionary_type(&field.field_type)?.java_type.clone();
                Some((field.name.clone(), java))
            })
            .collect();
        Ok(Shape {
            full_name: entity.full_name.clone(),
            fields,
            pk_names,
            relations,
            java_types,
        })
    })
}

fn key_pairs(relationship: &Relationship) -> Vec<(String, String)> {
    relationship
        .key_map
        .iter()
        .map(|pair| {
            let target = pair.related.clone().unwrap_or_else(|| pair.field_name.clone());
            (pair.field_name.clone(), target)
        })
        .collect()
}

fn relation_keys(relationship: &Relationship) -> Vec<String> {
    let mut keys = vec![relationship.name.clone()];
    if let Some(alias) = &relationship.short_alias {
        if !keys.iter().any(|key| key == alias) {
            keys.push(alias.clone());
        }
    }
    if relationship.title.is_none() {
        for name in [&relationship.related_entity_name, &relationship.related] {
            if !keys.iter().any(|key| key == name) {
                keys.push(name.clone());
            }
        }
    }
    keys
}

pub(super) fn entity_defined(facade: &EntityFacade, name: &str) -> bool {
    facade.with_entity(name, |_, _, _| Ok(())).is_ok()
}

pub(super) fn canonical_name(facade: &EntityFacade, name: &str) -> Result<String, Error> {
    facade.with_entity(name, |entity, _, _| Ok(entity.full_name.clone()))
}

pub(super) fn element_key(name: &str) -> String {
    let rest = name.rsplit(':').next().unwrap_or(name);
    rest.replace('-', "#")
}

pub(super) fn skip_type(file_type: Option<&str>, data_types: &[String]) -> bool {
    match file_type {
        Some(file_type) if !data_types.is_empty() => !data_types.iter().any(|allowed| allowed == file_type),
        _ => false,
    }
}

/// True when `components` is empty or names the component of `location`; a location that is not `component://` is
/// always in. Java's `componentNameList` narrows only the locations a load gathers itself, not one it is given.
pub fn location_in_components(location: &str, components: &[String]) -> bool {
    if components.is_empty() {
        return true;
    }
    match component_name(location) {
        Some(name) => components.iter().any(|allowed| allowed == name),
        None => true,
    }
}

fn component_name(location: &str) -> Option<&str> {
    let rest = location
        .strip_prefix("component://")
        .or_else(|| location.strip_prefix("component:"))?;
    let rest = rest.trim_start_matches('/');
    if rest.is_empty() {
        return None;
    }
    rest.split('/').next()
}

/// `classpath://` is a compatibility alias for a path under the framework directory (`service/`,
/// `entity/`, `data/`, `screen/`, `template/`). Other schemes use the entered factory's components.
fn resolve_location(facade: &EntityFacade, location: &str) -> Result<PathBuf, Error> {
    for prefix in ["classpath://", "classpath:"] {
        if let Some(rest) = location.strip_prefix(prefix) {
            return Ok(facade.framework_dir().join(rest.trim_start_matches('/')));
        }
    }
    (crate::hooks::get().locate)(location).map_err(|err| Error::new(err.message().to_string()))
}

pub(super) fn extension(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
}

fn is_data_file(path: &Path) -> bool {
    matches!(extension(path).as_str(), "xml" | "csv" | "json" | "zip")
}

/// A data file to read, from disk or built into the binary (moqui_lib::vfs).
fn read_data(path: &Path, location: &str) -> Result<Box<dyn std::io::Read + Send>, Error> {
    moqui_lib::vfs::open(path).map_err(|err| Error::new(format!("could not read {location}")).with_source(err))
}

/// A zip file, which is read by seeking: from disk only, as the binary has none built in.
fn open_data(path: &Path, location: &str) -> Result<std::fs::File, Error> {
    moqui_lib::proposal::check(path)
        .and_then(|()| std::fs::File::open(path))
        .map_err(|err| Error::new(format!("could not read {location}")).with_source(err))
}
