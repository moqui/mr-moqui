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

//! Dynamic view, entity data writer, and `EntityFacade.rest`.
//!
//! Parameters are an in-memory map. There is no HTTP listener.

use std::cell::Cell;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::rc::Rc;

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;
use moqui_db::model::{
    AliasAll, EntityDefinition, FieldAlias, KeyMap, MasterDefinition, MasterDetail, MemberEntity, PqAlias, Relationship,
};
use moqui_db::sql::{select_view_with, Condition, FieldRef, LimitOffset, OrderBy, SelectOptions};
use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, data_entries, is_empty, to_plain_string, Value};

use super::exec::{after_statement, query_tx};
use super::facade::EntityFacade;
use super::field_rw;
use super::find::FindValues;
use super::params::{map_row, view_columns};
use super::sensitive;
use super::value::{EntityArtifact, EntityValue};
use crate::error::ErrorKind;

const MAX_DEPTH: u32 = 32;
/// The largest `pageSize` a REST find reads, unless the `entity-facade` `rest-max-page-size` property sets another.
const DEFAULT_MAX_PAGE_SIZE: i64 = 1_000;
/// The most rows of a search form find with `pageNoLimit`, unless the `entity-facade` `screen-max-rows` sets another.
const DEFAULT_SCREEN_MAX_ROWS: i64 = 100_000;

/// Build a view from `parameters` and return its rows.
pub fn dynamic_view(
    facade: &EntityFacade,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<Vec<BTreeMap<String, Value>>, Error> {
    if !has_members(parameters) {
        return named_view(facade, entity_name, parameters);
    }
    let built = build_view(facade, entity_name, parameters)?;
    run_view(facade, &built, true)
}

/// Write records for one entity. `directory` or `file`/`filename` on a record is the destination.
///
/// A directory with no `fileType` writes XML, JSON, and CSV. `fileType` selects one of those.
/// The shapes follow `EntityDataWriterImpl`.
pub fn write_data(facade: &EntityFacade, entity_name: &str, records: &[BTreeMap<String, Value>]) -> Result<(), Error> {
    let snap = load_snap(facade, entity_name)?;
    let targets = destinations(&snap.full_name, records)?;
    let levels = writer_levels(records);
    let master = first_text(records, "master").filter(|text| !text.is_empty());
    let prefix = first_text(records, "prefix").unwrap_or_default();
    let iso = records.iter().any(|record| flag_at(record, "isoDateTime"));
    let mut nodes = Vec::with_capacity(records.len());
    for record in records {
        nodes.push(render_record(
            facade,
            &snap.full_name,
            &crate::entity::field_map(record.clone()),
            levels,
            master.as_deref(),
            None,
        )?);
    }
    let xml = render_xml(&nodes, &prefix, iso);
    let json = render_json(&nodes, iso);
    let csv = render_csv(&snap, records, iso);
    for (path, kind) in targets {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent)
                    .map_err(|err| Error::new(format!("could not create {}", parent.display())).with_source(err))?;
            }
        }
        if path.exists() {
            return Err(Error::new(format!("File {} already exists", path.display())));
        }
        let body = match kind {
            FileKind::Xml => xml.as_str(),
            FileKind::Json => json.as_str(),
            FileKind::Csv => csv.as_str(),
        };
        std::fs::write(&path, body)
            .map_err(|err| Error::new(format!("could not write {}", path.display())).with_source(err))?;
    }
    Ok(())
}

/// One record as the element `EntityValue.writeXmlText` writes inside an `<entity-facade-xml>` document, with its
/// dependents to `levels`.
pub fn xml_element(
    facade: &EntityFacade,
    entity_name: &str,
    fields: &crate::entity::FieldMap,
    levels: i64,
) -> Result<String, Error> {
    guarded_xml_element(facade, entity_name, fields, levels, RecordGuard::Full)
}

/// [`xml_element`] kept to what `guard` lets out: a sync partner's replica.
pub fn guarded_xml_element(
    facade: &EntityFacade,
    entity_name: &str,
    fields: &crate::entity::FieldMap,
    levels: i64,
    guard: RecordGuard,
) -> Result<String, Error> {
    let guard = GuardCache::new(guard);
    let node = render_record(facade, entity_name, fields, levels, None, guard.as_ref())?;
    let element = node.entity_key.replace('#', "-");
    let mut out = String::new();
    write_xml_node(&mut out, &node, &element, 1, "", false);
    Ok(out)
}

/// One record for a sync partner's replica ([`RecordGuard::Replica`]). The related entities it is written without are
/// added to `left_out`, whether or not the record has any of them.
pub fn replica_xml_element(
    facade: &EntityFacade,
    entity_name: &str,
    fields: &crate::entity::FieldMap,
    levels: i64,
    left_out: &mut std::collections::BTreeSet<String>,
) -> Result<String, Error> {
    let guard = GuardCache::new(RecordGuard::Replica);
    let node = render_record(facade, entity_name, fields, levels, None, guard.as_ref())?;
    if let Some(guard) = guard {
        left_out.extend(guard.left_out.into_inner().into_keys());
    }
    let element = node.entity_key.replace('#', "-");
    let mut out = String::new();
    write_xml_node(&mut out, &node, &element, 1, "", false);
    Ok(out)
}

/// One record as Java's `EntityValue.writeXmlText(writer, prefix, dependentLevels)` writes it, or with the `master`
/// definition (`writeXmlTextMaster`), and how many records that is (each dependent counts).
pub fn xml_text(
    facade: &EntityFacade,
    entity_name: &str,
    fields: &crate::entity::FieldMap,
    levels: i64,
    master: Option<&str>,
    prefix: &str,
) -> Result<(String, u64), Error> {
    let node = render_record(facade, entity_name, fields, levels, master, None)?;
    let count = xml_record_count(&node);
    Ok((xml_body(std::slice::from_ref(&node), prefix, false), count))
}

/// `EntityFacade.rest`. Operations are find, create, store, update, and delete.
///
/// `get`/`post`/`put`/`patch`/`delete` map the same way as `EntityFacadeImpl.rest`.
/// `path` is a list or a slash-separated string of elements after the entity name.
/// One relationship step is applied. `master`, `masterNameInPath`, `dependents`, and
/// `dependentLevels` follow the Java method.
/// Pagination numbers for the last entity REST list on this thread.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PageInfo {
    /// Only `X-Total-Count` is sent, as for a Service REST count.
    pub count_only: bool,
    pub total: i64,
    pub index: i64,
    pub size: i64,
    pub max_index: i64,
    pub range_low: i64,
    pub range_high: i64,
}

thread_local! {
    static WANT_PAGE: Cell<bool> = const { Cell::new(false) };
    static PAGE: Cell<Option<PageInfo>> = const { Cell::new(None) };
}

/// The next list `rest` records page numbers. A one-row find does not.
pub fn begin_page_info() {
    WANT_PAGE.with(|slot| slot.set(true));
    PAGE.with(|slot| slot.set(None));
}

/// Take the page numbers recorded by the last list, and stop recording.
pub fn take_page_info() -> Option<PageInfo> {
    WANT_PAGE.with(|slot| slot.set(false));
    PAGE.with(|slot| slot.take())
}

fn want_page_info() -> bool {
    WANT_PAGE.with(|slot| slot.get())
}

/// Record the page numbers of a list, or only the total of a count, for the response headers of a REST call that
/// asked for them.
pub fn note_page_info(
    limit: Option<i64>,
    offset: Option<i64>,
    parameters: &BTreeMap<String, Value>,
    total: i64,
    count_only: bool,
) {
    if !want_page_info() {
        return;
    }
    let mut info = page_numbers(&Page { limit, offset }, parameters, total);
    info.count_only = count_only;
    PAGE.with(|slot| slot.set(Some(info)));
}

pub fn rest(
    facade: &EntityFacade,
    operation: &str,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<Value, Error> {
    let verb = normalize_operation(operation)?;
    let mut parameters = parameters.clone();
    let target = resolve_target(facade, entity_name, &mut parameters)?;
    // As Java's `EntityFacadeImpl.rest`, identity-admin and secret-config entities are not readable, identity-admin
    // and `UserAccount` are not writable, and secret-config is writable only by ADMIN. Results never carry the
    // `UserAccount` password fields.
    let full_name = facade
        .with_entity(&target.entity_name, |entity, _, _| Ok(entity.full_name.clone()))
        .unwrap_or_else(|_| target.entity_name.clone());
    if verb == Verb::Find {
        // a view over a restricted entity (`UserGroupMemberUser`) reads what the entity refuses
        if sensitive::is_restricted_entity_or_view(facade, &full_name) {
            return Err(kinded(
                ErrorKind::Unauthorized,
                format!("Entity {full_name} is not available through generic entity REST"),
            ));
        }
    } else if sensitive::is_user_account_entity(&full_name)
        // the restricted entities, and those only their own services write (the entity audit log, Monitor's recovery
        // and ingest rows); a secret-config entity by ADMIN only
        || (sensitive::is_write_refused(facade, &full_name)
            && !(sensitive::is_secret_config_entity(&full_name) && (crate::hooks::get().in_group)("ADMIN")?))
    {
        return Err(kinded(
            ErrorKind::Unauthorized,
            format!("Entity {full_name} is not writable through generic entity REST"),
        ));
    } else if verb != Verb::Find && sensitive::account_owned_email_server(facade, &full_name, &parameters)? {
        // a mail account's own server is changed through the account, an ADMIN's write included
        return Err(kinded(
            ErrorKind::Unauthorized,
            "This mail server belongs to a mail account: it is changed in the account's own settings",
        ));
    } else if verb != Verb::Delete {
        if let Some(refusal) = super::custom_fields::write_refusal(facade, &full_name, &parameters) {
            return Err(kinded(ErrorKind::Validation, refusal));
        }
    }
    // Java's generic entity REST never reads without a limit: with `pageNoLimit` it still takes 100.
    parameters.remove("pageNoLimit");
    let result = rest_target(facade, verb, &target, &parameters)?;
    // a view's alias may rename a password field: its origin decides, not its name
    let renamed = sensitive::secret_fields(facade, &full_name);
    Ok(sensitive::strip_fields(
        sensitive::strip_user_account_secrets(result),
        &renamed,
    ))
}

fn rest_target(
    facade: &EntityFacade,
    verb: Verb,
    target: &Resolved,
    parameters: &BTreeMap<String, Value>,
) -> Result<Value, Error> {
    let operation = match verb {
        Verb::Find => return find_rest(facade, target, parameters),
        Verb::Create => "create",
        Verb::Store => "store",
        Verb::Update => "update",
        Verb::Delete => "delete",
    };
    write_rest(facade, operation, &target.entity_name, parameters)
}

/// Create, store, update and delete run the entity-auto service of the entity, as Java's `rest` does, so service
/// ECA rules, parameter validation and the status-flow check apply. As Java's entity REST handler, message errors
/// after the call are the error: those the call added are the caller's input; errors from before it mean it did not
/// run.
fn write_rest(
    facade: &EntityFacade,
    operation: &str,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<Value, Error> {
    let full_name = facade.with_entity(entity_name, |entity, _, _| Ok(entity.full_name.clone()))?;
    let errors = crate::hooks::get().message_errors;
    let before = errors().len();
    let results = crate::hooks::call(&format!("{operation}#{full_name}"), parameters, false)?;
    let after = errors();
    if !after.is_empty() {
        let kind = if before > 0 {
            ErrorKind::General
        } else {
            ErrorKind::Validation
        };
        return Err(kinded(kind, after.join("\n")));
    }
    Ok(value_map(results.into_iter().collect()))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Verb {
    Find,
    Create,
    Store,
    Update,
    Delete,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FileKind {
    Xml,
    Json,
    Csv,
}

impl FileKind {
    fn extension(self) -> &'static str {
        match self {
            Self::Xml => "xml",
            Self::Json => "json",
            Self::Csv => "csv",
        }
    }
}

struct EntitySnap {
    entity_name: String,
    full_name: String,
    short_alias: Option<String>,
    entity_key: String,
    /// Field names in definition order, or alias names for a view, as Java's `allFieldNameList`.
    fields: Vec<String>,
    pk_fields: Vec<String>,
    relationships: Vec<Relationship>,
    masters: Vec<MasterDefinition>,
}

impl EntitySnap {
    fn from_entity(entity: &EntityDefinition) -> Self {
        Self {
            entity_name: entity.entity_name.clone(),
            full_name: entity.full_name.clone(),
            entity_key: entity.short_alias.clone().unwrap_or_else(|| entity.full_name.clone()),
            short_alias: entity.short_alias.clone(),
            fields: entity.field_names().into_iter().map(str::to_string).collect(),
            pk_fields: entity.pk_field_names().into_iter().map(str::to_string).collect(),
            relationships: entity.relationships.clone(),
            masters: entity.masters.clone(),
        }
    }

    fn pk_names(&self) -> Vec<&str> {
        self.pk_fields.iter().map(String::as_str).collect()
    }

    fn label(&self) -> String {
        format!("{}:{}", self.short_alias.as_deref().unwrap_or(""), self.full_name)
    }

    fn master(&self, name: &str) -> Option<&MasterDefinition> {
        self.masters.iter().find(|master| master.name == name)
    }
}

struct Resolved {
    entity_name: String,
    master: Option<String>,
    levels: i64,
}

struct RecordNode {
    entity_key: String,
    fields: Vec<(String, Value)>,
    nested: Vec<NestedRecords>,
}

struct NestedRecords {
    name: String,
    one: bool,
    records: Vec<RecordNode>,
}

enum Expand<'a> {
    None,
    Dependents(i64),
    Master(&'a str),
    Details(&'a [MasterDetail]),
}

struct RenderCtx<'a> {
    expand: Expand<'a>,
    parent_pks: &'a HashSet<String>,
    /// Script master graphs must retain identities, including self-referential child primary keys.
    preserve_keys: bool,
    seen: &'a mut HashSet<String>,
    depth: u32,
    guard: Option<&'a GuardCache>,
}

/// How a record graph is kept to what generic access may see ([`sensitive::GenericAccess`]).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum RecordGuard {
    /// Every field and related record, for code (a script's master graph, a sync, a full backup).
    Full,
    /// An answer (entity REST, a Service REST entity resource): a restricted related entity is left out, the password
    /// fields too, and an encrypted field is answered as `<field>IsSet` (plans/archive/Security-Review-Medium.md SEC-RTE-06,
    /// SEC-DAT-03).
    Answer,
    /// A file of records (an export): a restricted related entity, the password fields and the encrypted fields are
    /// left out, so the file still loads (SEC-TLS-05).
    File,
    /// A replica for a sync partner: a related entity the partner's load refuses ([`sensitive::is_replica_refused`]) and
    /// the password fields are left out; the encrypted
    /// fields stay, as the partner's copy of the records needs them (plans/archive/Security-Review-Low.md SEC-DAT-08),
    /// carried as their stored ciphertext, which only the same keyring opens (plans/archive/Sealed-Secrets.md §3.10).
    Replica,
    /// A full backup (a holder of `ADMIN_BACKUP_DOWNLOAD`): every record and field, as [`Self::Full`], but each
    /// encrypted field as its stored ciphertext, never its plaintext (plans/archive/Sealed-Secrets.md §3.10).
    Backup,
}

impl RecordGuard {
    /// Whether an encrypted field goes out as its stored ciphertext ([`ciphertext_fields`]) rather than opened.
    #[must_use]
    pub fn carries_ciphertext(self) -> bool {
        matches!(self, Self::Replica | Self::Backup | Self::File)
    }
}

/// `value`'s fields as a bulk path carries them (an export, a snapshot, a backup, a sync partner's replica;
/// plans/archive/Sealed-Secrets.md §3.10): each encrypted field as the `v2` text it is stored as, which only this keyring opens
/// and only for this row, or left out when the value holds it opened (a value in a format of Moqui Java, which a
/// rewrap moves to `v2`) — never its plaintext. No field is decrypted to build it. `value` is of a find that read the
/// rows as stored ([`EntityFind::stored`](crate::entity::EntityFind::stored)): in a transaction-cache frame any other
/// gives them opened, and every encrypted field would be left out.
#[must_use]
pub fn ciphertext_fields(facade: &EntityFacade, value: &crate::entity::EntityValue) -> crate::entity::FieldMap {
    unopened_fields(facade, value, false, &mut |name| {
        tracing::warn!(
            "{}.{name} is left out of a bulk copy: its value is not in the v2 format (a rewrap moves it), and it is \
             never carried in clear",
            value.entity_name()
        );
    })
}

/// How many values of encrypted fields a file was written without, by `<field> of <entity>` ([`ciphertext_fields`]).
pub(crate) type LeftOut = BTreeMap<String, u64>;

/// [`ciphertext_fields`], with each value it leaves out counted in `left_out` for the writer to say.
pub(crate) fn counted_ciphertext_fields(
    facade: &EntityFacade,
    value: &crate::entity::EntityValue,
    left_out: &mut LeftOut,
) -> crate::entity::FieldMap {
    unopened_fields(facade, value, false, &mut |name| {
        *left_out
            .entry(format!("{name} of {}", value.entity_name()))
            .or_default() += 1;
    })
}

/// `value`'s fields for an answer that says only whether each encrypted field is set ([`RecordGuard::Answer`]): as
/// [`ciphertext_fields`], with a value the read left opened (a format of Moqui Java) kept for the answer to replace by
/// `<field>IsSet`. Nothing is decrypted to build it.
#[must_use]
pub fn answer_fields(facade: &EntityFacade, value: &crate::entity::EntityValue) -> crate::entity::FieldMap {
    unopened_fields(facade, value, true, &mut |_| {})
}

/// `value`'s fields as a script reads them, the localized ones in the user's locale, for an answer that leaves the
/// server with no more than entity REST answers of a record ([`sensitive::GenericAccess::conceal`]): `access` is the
/// [`sensitive::generic_access`] of its entity. Nothing is decrypted to build it. An encrypted field that the caller's
/// code emptied in its copy, so as not to answer it, is left out, whether it had a value or not: the copy does not say
/// whether the record has one.
#[must_use]
pub fn concealed_fields(
    facade: &EntityFacade,
    value: &crate::entity::EntityValue,
    access: &sensitive::GenericAccess,
) -> Vec<(String, Value)> {
    let mut fields = answer_fields(facade, value);
    fields.retain(|name, field| {
        let encrypted = || access.encrypted.iter().any(|encrypted| **encrypted == **name);
        !(moqui_lib::object::is_empty(field) && encrypted() && value.is_field_given(name))
    });
    for (name, key) in value.custom_field_keys() {
        fields.insert(std::sync::Arc::clone(name), key.clone());
    }
    let fields = value.localize(facade, fields, &|name| access.hidden(name));
    access.conceal(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_string(), value))
            .collect(),
    )
}

fn unopened_fields(
    facade: &EntityFacade,
    value: &crate::entity::EntityValue,
    keep_opened: bool,
    left_out: &mut dyn FnMut(&str),
) -> crate::entity::FieldMap {
    let encrypted = sensitive::encrypted_fields(facade, value.entity_name());
    if encrypted.is_empty() {
        return value.fields().clone();
    }
    let names: Vec<String> = match load_snap(facade, value.entity_name()) {
        Ok(snap) => snap.fields.clone(),
        Err(err) => {
            tracing::error!(error = %err, "{} is left out of a bulk copy: its definition is not read", value.entity_name());
            return crate::entity::FieldMap::new();
        }
    };
    let mut out = crate::entity::FieldMap::new();
    for name in &names {
        if !encrypted.iter().any(|field| field == name) {
            // a field that is not encrypted is read as it is stored; only a sealed field opens on a read
            if let Some(held) = value.get(name) {
                out.insert(std::sync::Arc::from(name.as_str()), held.clone());
            }
            continue;
        }
        if let Some(sealed) = value.sealed_field(name) {
            out.insert(std::sync::Arc::from(name.as_str()), Value::string(sealed.stored));
            continue;
        }
        match value.get(name) {
            None => {}
            Some(held) if held.is_null() || keep_opened => {
                out.insert(std::sync::Arc::from(name.as_str()), held.clone());
            }
            Some(_) => left_out(name),
        }
    }
    out
}

/// The guard of one render, with the [`sensitive::GenericAccess`] of each entity met.
struct GuardCache {
    kind: RecordGuard,
    /// What the related records were rendered without, for a data file's writer; for a replica the entities.
    left_out: std::cell::RefCell<LeftOut>,
    access: std::cell::RefCell<std::collections::HashMap<String, Rc<sensitive::GenericAccess>>>,
}

impl GuardCache {
    fn new(kind: RecordGuard) -> Option<Self> {
        (kind != RecordGuard::Full).then(|| Self {
            kind,
            left_out: std::cell::RefCell::default(),
            access: std::cell::RefCell::default(),
        })
    }

    fn access(&self, facade: &EntityFacade, entity_name: &str) -> Rc<sensitive::GenericAccess> {
        if let Some(found) = self.access.borrow().get(entity_name) {
            return Rc::clone(found);
        }
        let access = Rc::new(sensitive::generic_access(facade, entity_name));
        self.access
            .borrow_mut()
            .insert(entity_name.to_string(), Rc::clone(&access));
        access
    }

    fn fields(&self, access: &sensitive::GenericAccess, fields: Vec<(String, Value)>) -> Vec<(String, Value)> {
        match self.kind {
            RecordGuard::Full | RecordGuard::Backup => fields,
            RecordGuard::Answer => access.conceal(fields),
            RecordGuard::File => access.drop_hidden(fields),
            RecordGuard::Replica => fields.into_iter().filter(|(name, _)| !access.is_secret(name)).collect(),
        }
    }
}

struct BuiltView {
    view: EntityDefinition,
    condition: Option<Condition>,
    order: Vec<OrderBy>,
    page: LimitOffset,
}

struct Page {
    limit: Option<i64>,
    offset: Option<i64>,
}

fn normalize_operation(operation: &str) -> Result<Verb, Error> {
    if operation.is_empty() {
        return Err(Error::new("Operation (method) must be specified"));
    }
    match operation.to_ascii_lowercase().as_str() {
        "get" | "find" => Ok(Verb::Find),
        "post" | "create" => Ok(Verb::Create),
        "put" | "store" => Ok(Verb::Store),
        "patch" | "update" => Ok(Verb::Update),
        "delete" => Ok(Verb::Delete),
        _ => Err(kinded(ErrorKind::MethodNotAllowed, format!(
            "Operation [{operation}] not supported, must be one of: get, post, put, patch, or delete for HTTP request methods or find, create, store, update, or delete for direct entity operations"
        ))),
    }
}

fn resolve_target(
    facade: &EntityFacade,
    entity_name: &str,
    parameters: &mut BTreeMap<String, Value>,
) -> Result<Resolved, Error> {
    let (name, mut path) = split_path(entity_name, parameters);
    if name.is_empty() {
        return Err(kinded(
            ErrorKind::BadRequest,
            "No entity name or alias specified in path",
        ));
    }
    let first = load_snap(facade, &name).map_err(|err| kinded(ErrorKind::NotFound, err.message()))?;
    let mut master = optional_text(parameters, "master");
    if flag(parameters, "masterNameInPath") {
        if master.as_ref().is_none_or(String::is_empty) {
            if path.first().is_some_and(|element| first.master(element).is_some()) {
                master = Some(path.remove(0));
            } else {
                master = Some(String::from("default"));
            }
        }
        let master_name = master.as_deref().unwrap_or("default");
        if first.master(master_name).is_none() {
            return Err(Error::new(format!(
                "Master definition not found for entity [{}], tried master name [{master_name}]",
                first.full_name
            )));
        }
    }
    take_pk_path(&first, &mut path, parameters, false);
    let mut current = first;
    // As Java: each further element names a relationship, followed by the related entity's key values.
    while !path.is_empty() {
        let relationship_name = path.remove(0);
        let relationship = current
            .relationships
            .iter()
            .find(|relationship| relationship.matches(&relationship_name))
            .cloned()
            .ok_or_else(|| {
                kinded(
                    ErrorKind::NotFound,
                    format!(
                        "No relationship found with name or alias [{relationship_name}] on entity [{}]",
                        current.label()
                    ),
                )
            })?;
        let related =
            load_snap(facade, &relationship.related).map_err(|err| kinded(ErrorKind::NotFound, err.message()))?;
        take_pk_path(&related, &mut path, parameters, true);
        current = related;
    }
    Ok(Resolved {
        entity_name: current.full_name,
        master,
        levels: dependent_levels(parameters),
    })
}

fn split_path(entity_name: &str, parameters: &BTreeMap<String, Value>) -> (String, Vec<String>) {
    let mut parts = entity_name.split('/').map(str::to_string);
    let name = parts.next().unwrap_or_default();
    let mut path: Vec<String> = parts.filter(|part| !part.is_empty()).collect();
    if let Some(extra) = parameters.get("path") {
        match extra {
            Value::List(items) => path.extend(items.iter().map(text_of)),
            Value::String(text) => path.extend(text.split('/').filter(|part| !part.is_empty()).map(str::to_string)),
            other => path.push(text_of(other)),
        }
    }
    (name, path)
}

fn take_pk_path(
    snap: &EntitySnap,
    path: &mut Vec<String>,
    parameters: &mut BTreeMap<String, Value>,
    skip_existing: bool,
) {
    for name in snap.pk_names() {
        if path.is_empty() {
            break;
        }
        if skip_existing && parameters.contains_key(name) {
            continue;
        }
        let value = path.remove(0);
        if !value.is_empty() {
            parameters.insert(name.to_string(), Value::string(value));
        }
    }
}

fn find_rest(facade: &EntityFacade, target: &Resolved, parameters: &BTreeMap<String, Value>) -> Result<Value, Error> {
    let snap = load_snap(facade, &target.entity_name)?;
    let guard = GuardCache::new(RecordGuard::Answer);
    if pk_complete(&snap, parameters) {
        let mut find = facade.find(&snap.full_name)?;
        for name in snap.pk_names() {
            if let Some(value) = parameters.get(name) {
                find = find.eq(name, value.clone());
            }
        }
        let found = find.one()?.ok_or_else(|| {
            kinded(
                ErrorKind::NotFound,
                format!(
                    "No value found for entity [{}] with key {}",
                    snap.label(),
                    key_text(&snap, parameters)
                ),
            )
        })?;
        // an answer says whether an encrypted field is set: none is decrypted for it (plans/archive/Sealed-Secrets.md §3.10)
        let node = render_record(
            facade,
            found.entity_name(),
            &answer_fields(facade, &found),
            target.levels,
            target.master.as_deref(),
            guard.as_ref(),
        )?;
        return Ok(node_to_value(&node));
    }
    let find = list_find(facade, &snap.full_name, parameters)?;
    let page = Page {
        limit: find.limit_value(),
        offset: find.offset_value(),
    };
    let counter = want_page_info().then(|| find.clone());
    let rows = find.list()?;
    let mut items = Vec::with_capacity(rows.len());
    for row in rows.iter() {
        let node = render_record(
            facade,
            row.entity_name(),
            &answer_fields(facade, row),
            target.levels,
            target.master.as_deref(),
            guard.as_ref(),
        )?;
        items.push(node_to_value(&node));
    }
    if let Some(counter) = counter {
        if let Ok(total) = counter.count() {
            PAGE.with(|slot| slot.set(Some(page_numbers(&page, parameters, total))));
        }
    }
    Ok(Value::List(items))
}

/// As Java's list find: the search form conditions, order and paging of the parameters, and never more than 100 rows
/// when no page is asked for. This port also caps a page asked for at `entity-facade` `rest-max-page-size` (1000 by default).
fn list_find(
    facade: &EntityFacade,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<super::find::EntityFind, Error> {
    let find = facade
        .find(entity_name)?
        .generic_input(true)
        .search_form_map(parameters, &BTreeMap::new(), "", "", false)?
        .find;
    Ok(match find.limit_value() {
        None => find.limit(100),
        Some(limit) if limit > max_page_size() => {
            let index = parameters.get("pageIndex").and_then(value_i64).unwrap_or(0).max(0);
            find.offset(index.saturating_mul(max_page_size()))
                .limit(max_page_size())
        }
        Some(_) => find,
    })
}

fn page_numbers(page: &Page, parameters: &BTreeMap<String, Value>, total: i64) -> PageInfo {
    let index = parameters
        .get("pageIndex")
        .and_then(value_i64)
        .unwrap_or_else(|| match (page.offset, page.limit) {
            (Some(offset), Some(limit)) if limit > 0 => offset / limit,
            _ => 0,
        })
        .max(0);
    let size = page.limit.unwrap_or(total.max(0));
    let divisor = if size > 0 { size } else { 1 };
    let max_index = if total <= 0 { 0 } else { (total - 1) / divisor };
    let range_low = if total <= 0 {
        0
    } else {
        index.saturating_mul(divisor).saturating_add(1)
    };
    let range_high = index.saturating_mul(divisor).saturating_add(size).min(total.max(0));
    PageInfo {
        count_only: false,
        total,
        index,
        size,
        max_index,
        range_low,
        range_high,
    }
}

/// The conf's `entity-facade` `rest-max-page-size`, else [`DEFAULT_MAX_PAGE_SIZE`].
/// Service REST entity lists are capped at it too, and so is a request's `pageSize` of a search form find
/// (`EntityFind::search_form_map`, SEC-DAT-09).
pub fn rest_max_page_size() -> i64 {
    max_page_size()
}

fn max_page_size() -> i64 {
    conf_number("rest-max-page-size", DEFAULT_MAX_PAGE_SIZE)
}

/// The conf's `entity-facade` `screen-max-rows`, else [`DEFAULT_SCREEN_MAX_ROWS`]: the rows a search form find with
/// `pageNoLimit=true` (an export) reads at most (SEC-DAT-09).
pub fn screen_max_rows() -> i64 {
    conf_number("screen-max-rows", DEFAULT_SCREEN_MAX_ROWS)
}

/// A whole number above 0 from the conf's `entity-facade` attribute `name`, else `default`.
fn conf_number(name: &str, default: i64) -> i64 {
    (crate::hooks::get().conf_setting)("entity-facade", name)
        .parse::<i64>()
        .ok()
        .filter(|size| *size > 0)
        .unwrap_or(default)
}

fn pk_complete(snap: &EntitySnap, parameters: &BTreeMap<String, Value>) -> bool {
    let names = snap.pk_names();
    !names.is_empty()
        && names
            .iter()
            .all(|name| parameters.get(*name).is_some_and(|value| !is_empty(value)))
}

fn key_text(snap: &EntitySnap, parameters: &BTreeMap<String, Value>) -> String {
    let mut parts = Vec::new();
    for name in snap.pk_names() {
        let shown = parameters.get(name).map(text_of).unwrap_or_default();
        parts.push(format!("{name}={shown}"));
    }
    parts.join(", ")
}

/// A master graph for a script find, using the same expansion and authorization as entity REST.
pub fn master_value(facade: &EntityFacade, record: &EntityValue, master: &str) -> Result<Value, Error> {
    guarded_master_value(facade, record, master, RecordGuard::Full)
}

/// [`master_value`] kept to what `guard` lets generic access see: a Service REST entity resource's answer.
pub fn guarded_master_value(
    facade: &EntityFacade,
    record: &EntityValue,
    master: &str,
    guard: RecordGuard,
) -> Result<Value, Error> {
    let mut seen = HashSet::new();
    let parent_pks = HashSet::new();
    let guard = GuardCache::new(guard);
    let mut ctx = RenderCtx {
        expand: Expand::Master(master),
        parent_pks: &parent_pks,
        preserve_keys: true,
        seen: &mut seen,
        depth: 0,
        guard: guard.as_ref(),
    };
    render(facade, record.entity_name(), record.fields(), &mut ctx).map(|node| node_to_value(&node))
}

/// Flatten a plain master graph to typed values, inheriting primary keys and relationship key mappings.
/// As in Java, read-only relationships and unrelated metadata maps are not persisted.
pub fn values_from_plain_map(
    facade: &EntityFacade,
    map: &moqui_lib::object::ValueMap,
    entity: &str,
) -> Result<Vec<EntityValue>, Error> {
    fn add(
        facade: &EntityFacade,
        map: &moqui_lib::object::ValueMap,
        entity: &str,
        inherited: &BTreeMap<String, Value>,
        depth: u32,
        out: &mut Vec<EntityValue>,
    ) -> Result<(), Error> {
        if depth > MAX_DEPTH {
            return Err(Error::new("Entity graph exceeds maximum depth"));
        }
        let (full_name, fields, pks, relationships) = facade.with_entity(entity, |ed, _, _| {
            Ok((
                ed.full_name.clone(),
                ed.field_names().into_iter().map(str::to_string).collect::<Vec<_>>(),
                ed.pk_field_names().into_iter().map(str::to_string).collect::<Vec<_>>(),
                ed.relationships.clone(),
            ))
        })?;
        let mut row = facade.make_value(&full_name)?;
        for field in &fields {
            if let Some(value) = map.get(field).or_else(|| inherited.get(field)) {
                row.set(field, value.clone());
            }
        }
        let mut shared = inherited.clone();
        for pk in &pks {
            if let Some(value) = row.get(pk) {
                shared.insert(pk.clone(), value.clone());
            }
        }
        let row_index = out.len();
        out.push(row);
        for (name, value) in map {
            if fields.contains(name) {
                continue;
            }
            let Some(rel) = relationships
                .iter()
                .find(|rel| rel.name == *name || rel.short_alias.as_deref() == Some(name))
            else {
                continue;
            };
            if !rel.mutable {
                continue;
            }
            let mut keys = shared.clone();
            for (source, target) in &rel.key_pairs {
                if let Some(value) = out[row_index].get(source) {
                    keys.insert(target.clone(), value.clone());
                }
            }
            match value {
                Value::Map(child) => add(facade, child, &rel.related, &keys, depth + 1, out)?,
                Value::List(children) => {
                    for child in children {
                        if let Value::Map(child) = child {
                            add(facade, child, &rel.related, &keys, depth + 1, out)?;
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(())
    }
    let mut out = Vec::new();
    add(facade, map, entity, &BTreeMap::new(), 0, &mut out)?;
    Ok(out)
}

fn render_record(
    facade: &EntityFacade,
    entity_name: &str,
    fields: &crate::entity::FieldMap,
    levels: i64,
    master: Option<&str>,
    guard: Option<&GuardCache>,
) -> Result<RecordNode, Error> {
    let parent = HashSet::new();
    let mut seen = HashSet::new();
    let expand = match master {
        Some(name) => Expand::Master(name),
        None if levels > 0 => Expand::Dependents(levels),
        None => Expand::None,
    };
    let mut ctx = RenderCtx {
        expand,
        parent_pks: &parent,
        preserve_keys: false,
        seen: &mut seen,
        depth: 0,
        guard,
    };
    render(facade, entity_name, fields, &mut ctx)
}

fn render(
    facade: &EntityFacade,
    entity_name: &str,
    fields: &crate::entity::FieldMap,
    ctx: &mut RenderCtx<'_>,
) -> Result<RecordNode, Error> {
    let snap = load_snap(facade, entity_name)?;
    let mut node = RecordNode {
        entity_key: snap.entity_key.clone(),
        fields: Vec::new(),
        nested: Vec::new(),
    };
    let access = ctx.guard.map(|guard| guard.access(facade, &snap.full_name));
    for name in &snap.fields {
        if !ctx.preserve_keys && ctx.parent_pks.contains(name) {
            continue;
        }
        let Some(value) = fields.get(name.as_str()) else {
            continue;
        };
        // an answer says whether an encrypted field is set, so an empty one is kept for that
        let answered_empty = ctx.guard.is_some_and(|guard| guard.kind == RecordGuard::Answer)
            && access.as_ref().is_some_and(|access| access.encrypted.contains(name));
        if value.is_null() && !answered_empty {
            continue;
        }
        node.fields.push((name.clone(), value.clone()));
    }
    if let (Some(guard), Some(access)) = (ctx.guard, access.as_ref()) {
        node.fields = guard.fields(access, std::mem::take(&mut node.fields));
    }
    let seen_id = seen_key(&snap, fields);
    if ctx.depth >= MAX_DEPTH || !ctx.seen.insert(seen_id) {
        return Ok(node);
    }
    attach(facade, &snap, fields, &mut node, ctx)?;
    Ok(node)
}

fn seen_key(snap: &EntitySnap, fields: &crate::entity::FieldMap) -> String {
    let mut key = snap.full_name.clone();
    for name in snap.pk_names() {
        key.push('\u{1f}');
        if let Some(value) = fields.get(name) {
            key.push_str(&text_of(value));
        }
    }
    key
}

fn attach(
    facade: &EntityFacade,
    snap: &EntitySnap,
    fields: &crate::entity::FieldMap,
    node: &mut RecordNode,
    ctx: &mut RenderCtx<'_>,
) -> Result<(), Error> {
    match &ctx.expand {
        Expand::None => Ok(()),
        Expand::Dependents(levels) if *levels <= 0 => Ok(()),
        Expand::Dependents(levels) => {
            let levels = *levels;
            attach_dependents(facade, snap, fields, node, levels, ctx)
        }
        Expand::Master(name) => {
            let name = (*name).to_string();
            let details = snap.master(&name).map(|master| master.details.clone()).ok_or_else(|| {
                Error::new(format!(
                    "No master definition found for name [{name}] on entity [{}]",
                    snap.full_name
                ))
            })?;
            attach_detail_list(facade, snap, fields, node, &details, ctx)
        }
        Expand::Details(details) => {
            let details = details.to_vec();
            attach_detail_list(facade, snap, fields, node, &details, ctx)
        }
    }
}

fn attach_dependents(
    facade: &EntityFacade,
    snap: &EntitySnap,
    fields: &crate::entity::FieldMap,
    node: &mut RecordNode,
    levels: i64,
    ctx: &mut RenderCtx<'_>,
) -> Result<(), Error> {
    let relationships = snap.relationships.clone();
    for relationship in relationships {
        if !is_dependent(facade, snap, &relationship)? {
            continue;
        }
        push_related(
            facade,
            snap,
            fields,
            node,
            &relationship,
            Expand::Dependents(levels - 1),
            ctx,
        )?;
    }
    Ok(())
}

fn attach_detail_list(
    facade: &EntityFacade,
    snap: &EntitySnap,
    fields: &crate::entity::FieldMap,
    node: &mut RecordNode,
    details: &[MasterDetail],
    ctx: &mut RenderCtx<'_>,
) -> Result<(), Error> {
    for detail in details {
        let Some(relationship) = snap
            .relationships
            .iter()
            .find(|relationship| relationship.matches(&detail.relationship))
            .cloned()
        else {
            return Err(Error::new(format!(
                "No relationship found with name or alias [{}] on entity [{}]",
                detail.relationship,
                snap.label()
            )));
        };
        let combined = combined_details(facade, &relationship, detail)?;
        push_related(
            facade,
            snap,
            fields,
            node,
            &relationship,
            Expand::Details(&combined),
            ctx,
        )?;
    }
    Ok(())
}

fn combined_details(
    facade: &EntityFacade,
    relationship: &Relationship,
    detail: &MasterDetail,
) -> Result<Vec<MasterDetail>, Error> {
    let mut combined = detail.details.clone();
    if let Some(name) = &detail.use_master {
        let related = load_snap(facade, &relationship.related)?;
        let master = related.master(name).cloned().ok_or_else(|| {
            Error::new(format!(
                "Invalid use-master value [{name}], master not found on {}",
                related.full_name
            ))
        })?;
        combined.extend(master.details);
    }
    Ok(combined)
}

fn push_related(
    facade: &EntityFacade,
    snap: &EntitySnap,
    fields: &crate::entity::FieldMap,
    node: &mut RecordNode,
    relationship: &Relationship,
    expand: Expand<'_>,
    ctx: &mut RenderCtx<'_>,
) -> Result<(), Error> {
    let one = relationship.relationship_type.starts_with("one");
    // a related entity generic access does not read (`UserLoginKey` below `UserAccount`) is not read here either
    if ctx
        .guard
        .is_some_and(|guard| guard.kind != RecordGuard::Backup && !guard.access(facade, &relationship.related).read)
    {
        return Ok(());
    }
    // nor one that the replica would refuse, and with it the whole of the sync
    if let Some(guard) = ctx.guard.filter(|guard| guard.kind == RecordGuard::Replica) {
        if sensitive::is_replica_refused(facade, &relationship.related) {
            guard.left_out.borrow_mut().insert(relationship.related.clone(), 1);
            return Ok(());
        }
    }
    let stored = ctx.guard.is_some_and(|guard| guard.kind.carries_ciphertext());
    let rows = related_rows(facade, relationship, fields, one, stored)?;
    if rows.is_empty() {
        return Ok(());
    }
    let mut next_pks = ctx.parent_pks.clone();
    for name in snap.pk_names() {
        next_pks.insert(name.to_string());
    }
    let mut records = Vec::new();
    for row in rows {
        let child_name = row.entity_name().to_string();
        let child_fields = match ctx.guard.map(|guard| (guard.kind, guard)) {
            Some((RecordGuard::Backup, guard)) => {
                counted_ciphertext_fields(facade, &row, &mut guard.left_out.borrow_mut())
            }
            Some((kind, _)) if kind.carries_ciphertext() => ciphertext_fields(facade, &row),
            Some((RecordGuard::Answer, _)) => answer_fields(facade, &row),
            _ => row.fields().clone(),
        };
        let depth = ctx.depth + 1;
        let mut child_ctx = RenderCtx {
            expand: match &expand {
                Expand::None => Expand::None,
                Expand::Dependents(levels) => Expand::Dependents(*levels),
                Expand::Master(name) => Expand::Master(name),
                Expand::Details(details) => Expand::Details(details),
            },
            parent_pks: &next_pks,
            preserve_keys: ctx.preserve_keys,
            seen: ctx.seen,
            depth,
            guard: ctx.guard,
        };
        records.push(render(facade, &child_name, &child_fields, &mut child_ctx)?);
    }
    node.nested.push(NestedRecords {
        name: relation_entry(relationship),
        one,
        records,
    });
    Ok(())
}

fn is_dependent(facade: &EntityFacade, source: &EntitySnap, relationship: &Relationship) -> Result<bool, Error> {
    let related = load_snap(facade, &relationship.related)?;
    Ok(related.relationships.iter().any(|back| {
        let one = back.relationship_type == "one" || back.relationship_type == "one-nofk";
        let points_here = back.related == source.full_name || back.related_entity_name == source.entity_name;
        one && back.title == relationship.title && points_here
    }))
}

fn relation_entry(relationship: &Relationship) -> String {
    relationship
        .short_alias
        .clone()
        .filter(|alias| !alias.is_empty())
        .unwrap_or_else(|| relationship.name.clone())
}

fn related_rows(
    facade: &EntityFacade,
    relationship: &Relationship,
    source_fields: &crate::entity::FieldMap,
    one: bool,
    stored: bool,
) -> Result<Vec<EntityValue>, Error> {
    let target = load_snap(facade, &relationship.related)?;
    let pairs = relationship.key_pairs.clone();
    let mut find = facade.find(&target.full_name)?;
    if stored {
        find = find.stored();
    }
    let mut bound = false;
    for (source_name, target_name) in pairs {
        let Some(value) = source_fields.get(source_name.as_str()) else {
            continue;
        };
        if is_empty(value) {
            continue;
        }
        find = find.eq(&target_name, value.clone());
        bound = true;
    }
    for key_value in &relationship.key_values {
        find = find.eq(&key_value.related, Value::string(&key_value.value));
        bound = true;
    }
    if !bound {
        return Ok(Vec::new());
    }
    if one {
        Ok(find.one()?.into_iter().collect())
    } else {
        Ok(find.list()?.values().to_vec())
    }
}

/// The related entity's full name and the `(field, related field)` pairs of a relationship.
pub(crate) fn relationship_pairs(
    facade: &EntityFacade,
    entity_name: &str,
    relationship_name: &str,
) -> Result<(String, Vec<(String, String)>), Error> {
    // Only the related name and the key pairs: a data feed walks a document path through here for each record a load
    // writes, and the whole relationship, or a snapshot of the related entity, is a copy of hundreds of relationships.
    let (related, key_pairs) = facade.with_entity(entity_name, |entity, _, _| {
        let relationship = entity.relationship(relationship_name).ok_or_else(|| {
            Error::new(format!(
                "No relationship found with name or alias [{relationship_name}] on entity [{}]",
                entity.full_name
            ))
        })?;
        Ok((relationship.related.clone(), relationship.key_pairs.clone()))
    })?;
    let target = facade.with_entity(&related, |entity, _, _| Ok(entity.full_name.clone()))?;
    Ok((target, key_pairs))
}

fn node_to_value(node: &RecordNode) -> Value {
    let mut entries = Vec::new();
    for (name, value) in &node.fields {
        entries.push((name.clone(), value.clone()));
    }
    entries.push(("_entity".to_string(), Value::string(&node.entity_key)));
    for nested in &node.nested {
        if nested.records.is_empty() {
            continue;
        }
        if nested.one {
            entries.push((nested.name.clone(), node_to_value(&nested.records[0])));
        } else {
            let items = nested.records.iter().map(node_to_value).collect();
            entries.push((nested.name.clone(), Value::List(items)));
        }
    }
    value_map(entries)
}

fn has_members(parameters: &BTreeMap<String, Value>) -> bool {
    param(parameters, &["member-entity", "memberEntity"]).is_some()
        || param(parameters, &["member-relationship", "memberRelationship"]).is_some()
}

fn named_view(
    facade: &EntityFacade,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<Vec<BTreeMap<String, Value>>, Error> {
    let name = param(parameters, &["view-entity", "viewEntity"])
        .map(text_of)
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| entity_name.to_string());
    let is_view = match facade.with_entity(&name, |entity, _, _| Ok(entity.is_view)) {
        Ok(is_view) => is_view,
        Err(_) => {
            return Err(Error::new(format!("dynamic view {entity_name} needs a member-entity")));
        }
    };
    if !is_view {
        return Err(Error::new(format!("dynamic view {entity_name} needs a member-entity")));
    }
    let filters = facade.with_entity(&name, |entity, _, _| Ok(named_filters(entity, parameters)))?;
    let mut find = facade.find(&name)?;
    for (field, value) in filters {
        find = find.eq(&field, value);
    }
    if let Some(value) = param(parameters, &["order-by", "orderBy", "orderByField"]) {
        for entry in parse_order(value) {
            find = find.order_by_entry(entry);
        }
    }
    let page = explicit_page(parameters);
    if let Some(limit) = page.limit {
        find = find.limit(limit);
    }
    if let Some(offset) = page.offset {
        find = find.offset(offset);
    }
    let rows = find.list()?;
    Ok(rows.iter().map(|row| crate::entity::string_map(row.fields())).collect())
}

fn named_filters(entity: &EntityDefinition, parameters: &BTreeMap<String, Value>) -> Vec<(String, Value)> {
    let mut names = Vec::new();
    for field in &entity.fields {
        names.push(field.name.clone());
    }
    for alias in &entity.aliases {
        if alias.function.is_none() {
            names.push(alias.name.clone());
        }
    }
    let mut filters = Vec::new();
    for name in names {
        if is_control(&name) {
            continue;
        }
        if let Some(value) = parameters.get(&name) {
            if !is_empty(value) {
                filters.push((name, value.clone()));
            }
        }
    }
    filters
}

fn build_view(
    facade: &EntityFacade,
    entity_name: &str,
    parameters: &BTreeMap<String, Value>,
) -> Result<BuiltView, Error> {
    let mut members = Vec::new();
    let mut conditions = Vec::new();
    if let Some(value) = param(parameters, &["member-entity", "memberEntity"]) {
        for spec in map_list(value) {
            members.push(member_from_spec(facade, &spec)?);
        }
    }
    if let Some(value) = param(parameters, &["member-relationship", "memberRelationship"]) {
        for spec in map_list(value) {
            add_relationship_member(facade, &mut members, &mut conditions, &spec)?;
        }
    }
    if members.is_empty() {
        return Err(Error::new(format!("dynamic view {entity_name} needs a member-entity")));
    }
    let mut aliases = Vec::new();
    let mut pq_aliases = Vec::new();
    if let Some(value) = param(parameters, &["alias"]) {
        for spec in map_list(value) {
            match pq_alias_from_spec(&spec)? {
                Some(pq_alias) => pq_aliases.push(pq_alias),
                None => aliases.push(alias_from_spec(&spec)?),
            }
        }
    }
    let mut alias_alls = Vec::new();
    if let Some(value) = param(parameters, &["alias-all", "aliasAll"]) {
        for spec in map_list(value) {
            alias_alls.push(alias_all_from_spec(&spec)?);
        }
    }
    if let Some(value) = parameters.get("condition") {
        conditions.extend(parse_conditions(value)?);
    }
    let order = param(parameters, &["order-by", "orderBy", "orderByField"])
        .map(parse_order)
        .unwrap_or_default();
    let page = explicit_page(parameters);
    let mut view = blank_view(entity_name);
    view.member_entities = members;
    view.aliases = aliases;
    view.pq_aliases = pq_aliases;
    view.alias_alls = alias_alls;
    Ok(BuiltView {
        view,
        condition: and_all(conditions),
        order,
        page: LimitOffset {
            limit: page.limit,
            offset: page.offset,
        },
    })
}

fn member_from_spec(facade: &EntityFacade, spec: &Value) -> Result<MemberEntity, Error> {
    let entity_alias = req_string(spec, &["entity-alias", "entityAlias"], "member-entity entity-alias")?;
    let entity_name = req_string(spec, &["entity-name", "entityName"], "member-entity entity-name")?;
    let full_name = load_snap(facade, &entity_name)?.full_name;
    let key_map = map_get(spec, &["key-map", "keyMap"])
        .map(parse_key_map)
        .unwrap_or_default();
    Ok(MemberEntity {
        join_from_alias: optional_string(spec, &["join-from-alias", "joinFromAlias"]),
        join_optional: map_get(spec, &["join-optional", "joinOptional"]).is_some_and(flag_value),
        key_map,
        ..MemberEntity::new(entity_alias, full_name)
    })
}

/// `select_view` joins `member-entity` only, so a relationship member is expanded here.
fn add_relationship_member(
    facade: &EntityFacade,
    members: &mut Vec<MemberEntity>,
    conditions: &mut Vec<Condition>,
    spec: &Value,
) -> Result<(), Error> {
    let entity_alias = req_string(
        spec,
        &["entity-alias", "entityAlias"],
        "member-relationship entity-alias",
    )?;
    let join_from = req_string(
        spec,
        &["join-from-alias", "joinFromAlias"],
        "member-relationship join-from-alias",
    )?;
    let relationship_name = req_string(spec, &["relationship"], "member-relationship relationship")?;
    let optional = map_get(spec, &["join-optional", "joinOptional"]).is_some_and(flag_value);
    push_relationship_member(
        facade,
        members,
        conditions,
        &entity_alias,
        &join_from,
        &relationship_name,
        optional,
    )
}

/// Join `relationship` from the member `join_from` as `entity_alias`. A key value on the
/// relationship becomes a condition.
fn push_relationship_member(
    facade: &EntityFacade,
    members: &mut Vec<MemberEntity>,
    conditions: &mut Vec<Condition>,
    entity_alias: &str,
    join_from: &str,
    relationship_name: &str,
    optional: bool,
) -> Result<(), Error> {
    let entity_alias = entity_alias.to_string();
    let join_from = join_from.to_string();
    let source = members
        .iter()
        .find(|member| member.entity_alias == join_from)
        .cloned()
        .ok_or_else(|| {
            Error::new(format!(
                "member-relationship {entity_alias} join-from-alias {join_from} was not found"
            ))
        })?;
    let relationship = facade.with_entity(&source.entity_name, |entity, _, _| {
        entity.relationship(relationship_name).cloned().ok_or_else(|| {
            Error::new(format!(
                "No relationship found with name or alias [{relationship_name}] on entity [{}:{}]",
                entity.short_alias.as_deref().unwrap_or(""),
                entity.full_name
            ))
        })
    })?;
    // only the related entity's full name: a snapshot of it (fields, relationships, masters) was 2.8% of a Mantle
    // service call's time, made for each relationship member of each data document read
    let target_name = facade.with_entity(&relationship.related, |entity, _, _| Ok(entity.full_name.clone()))?;
    let key_map = relationship
        .key_pairs
        .iter()
        .cloned()
        .map(|(field_name, related)| KeyMap {
            field_name,
            related: Some(related),
        })
        .collect();
    members.push(MemberEntity {
        join_from_alias: Some(join_from),
        join_optional: optional,
        key_map,
        ..MemberEntity::new(entity_alias.clone(), target_name)
    });
    for key_value in relationship.key_values {
        conditions.push(Condition::equals(
            FieldRef::aliased(entity_alias.clone(), key_value.related),
            Value::string(key_value.value),
        ));
    }
    Ok(())
}

fn alias_from_spec(spec: &Value) -> Result<FieldAlias, Error> {
    Ok(FieldAlias {
        entity_alias: optional_string(spec, &["entity-alias", "entityAlias"]),
        name: req_string(spec, &["name"], "alias name")?,
        field: optional_string(spec, &["field"]),
        function: optional_string(spec, &["function"]),
        field_type: optional_string(spec, &["type", "field-type", "fieldType"]),
        default_display: optional_string(spec, &["default-display", "defaultDisplay"]).map(|value| value == "true"),
        ..FieldAlias::default()
    })
}

/// An alias with `pq-expression`, as Java's `addPqExprAlias`. It is not selected, and the rows a dynamic view returns
/// are plain maps, as Java's `getPlainValueMap`, so it only keeps `alias-all` from that name.
fn pq_alias_from_spec(spec: &Value) -> Result<Option<PqAlias>, Error> {
    let Some(expression) = optional_string(spec, &["pq-expression", "pqExpression"]) else {
        return Ok(None);
    };
    Ok(Some(PqAlias {
        name: req_string(spec, &["name"], "alias name")?,
        expression,
        default_display: optional_string(spec, &["default-display", "defaultDisplay"])
            .is_some_and(|value| value == "true"),
    }))
}

fn alias_all_from_spec(spec: &Value) -> Result<AliasAll, Error> {
    Ok(AliasAll {
        entity_alias: req_string(spec, &["entity-alias", "entityAlias"], "alias-all entity-alias")?,
        prefix: optional_string(spec, &["prefix"]),
        exclude: map_get(spec, &["exclude"]).map(string_list).unwrap_or_default(),
    })
}

fn parse_key_map(value: &Value) -> Vec<KeyMap> {
    match value {
        Value::Map(map) => map
            .iter()
            .map(|(field, related)| KeyMap {
                field_name: field.clone(),
                related: Some(text_of(related)).filter(|text| !text.is_empty()),
            })
            .collect(),
        Value::List(items) => items
            .iter()
            .filter_map(|item| {
                let field_name = optional_string(item, &["field-name", "fieldName"])?;
                Some(KeyMap {
                    field_name,
                    related: optional_string(item, &["related", "related-field-name", "relatedFieldName"]),
                })
            })
            .collect(),
        _ => Vec::new(),
    }
}

fn parse_conditions(value: &Value) -> Result<Vec<Condition>, Error> {
    Ok(match value {
        Value::Map(map) => map
            .iter()
            .map(|(field, item)| Condition::equals(field_ref(field), item.clone()))
            .collect(),
        Value::List(items) => {
            let mut conditions = Vec::new();
            for item in items {
                conditions.extend(condition_item(item)?);
            }
            conditions
        }
        _ => Vec::new(),
    })
}

/// One `{field, operator, value}` of a dynamic view's conditions; an item with no field or no value is none. The operator
/// is an `econdition`'s (`equals` when absent), Java's `-than` and `not-equal` spellings too; another name is refused,
/// where it was taken as `equals` (Big-Reviews1 4.2).
fn condition_item(spec: &Value) -> Result<Option<Condition>, Error> {
    let (Some(name), Some(value)) = (
        optional_string(spec, &["field-name", "fieldName", "field"]),
        map_get(spec, &["value"]).cloned(),
    ) else {
        return Ok(None);
    };
    let field = match optional_string(spec, &["entity-alias", "entityAlias"]) {
        Some(alias) => FieldRef::aliased(alias, name),
        None => FieldRef::new(name),
    };
    let op = optional_string(spec, &["operator", "op"]).unwrap_or_else(|| String::from("equals"));
    let operator = match op.as_str() {
        "not-equal" => "not-equals",
        "greater-than" => "greater",
        "less-than" => "less",
        "greater-than-equal-to" => "greater-equals",
        "less-than-equal-to" => "less-equals",
        other => other,
    };
    moqui_db::sql::comparison(field, operator, value)
        .map(Some)
        .map_err(|err| kinded(ErrorKind::BadRequest, err.message()))
}

fn field_ref(token: &str) -> FieldRef {
    match token.split_once('.') {
        Some((alias, name)) if !alias.is_empty() && !name.is_empty() => FieldRef::aliased(alias, name),
        _ => FieldRef::new(token),
    }
}

fn and_all(conditions: Vec<Condition>) -> Option<Condition> {
    match conditions.len() {
        0 => None,
        1 => conditions.into_iter().next(),
        _ => Some(Condition::and(conditions)),
    }
}

fn explicit_page(parameters: &BTreeMap<String, Value>) -> Page {
    Page {
        limit: param(parameters, &["limit"])
            .and_then(value_i64)
            .map(|number| number.max(0)),
        offset: param(parameters, &["offset"])
            .and_then(value_i64)
            .map(|number| number.max(0)),
    }
}

fn blank_view(entity_name: &str) -> EntityDefinition {
    match entity_name.rsplit_once('.') {
        Some((package_name, name)) if !package_name.is_empty() && !name.is_empty() => {
            EntityDefinition::new_view(name, package_name)
        }
        _ => EntityDefinition::new_view(entity_name, "dynamic"),
    }
}

/// Run a built view. With `authorize`, reading it needs `view` authorization on each member entity, and the entity
/// filters of each authorizing record apply, as a find of each member would.
fn run_view(facade: &EntityFacade, built: &BuiltView, authorize: bool) -> Result<Vec<BTreeMap<String, Value>>, Error> {
    let mut prepared = prepare_view(facade, built, authorize)?;
    let rows = query_tx(&prepared.tx, &prepared.sql, &prepared.params)?;
    after_statement(facade, &prepared.tx, false);
    let mut out = Vec::with_capacity(rows.len());
    for row in rows {
        out.push(prepared.row(facade, row)?);
    }
    Ok(out)
}

/// A built view's statement, ready to run, with the member artifacts it pushed while it runs.
struct PreparedView {
    view: EntityDefinition,
    sql: String,
    params: Vec<Value>,
    columns: Vec<(std::sync::Arc<str>, String)>,
    tx: crate::transaction::TransactionManager,
    /// What is noted of the rows for the tab that shows them ([`super::watch`]).
    watch: Option<super::watch::rows::RowWatch>,
    _artifacts: Vec<EntityArtifact>,
}

impl PreparedView {
    /// A database row as the view's fields, read as a find reads them.
    fn row(&mut self, facade: &EntityFacade, row: crate::driver::DbRow) -> Result<BTreeMap<String, Value>, Error> {
        let mapped = map_row(&self.columns, row);
        if let Some(watch) = &mut self.watch {
            watch.note(&mapped);
        }
        let row = field_rw::after_read(facade, &self.view, mapped)?;
        Ok(row.into_iter().map(|(name, value)| (name.to_string(), value)).collect())
    }
}

fn prepare_view(facade: &EntityFacade, built: &BuiltView, authorize: bool) -> Result<PreparedView, Error> {
    let anchor = built
        .view
        .member_entities
        .first()
        .map(|member| member.entity_name.clone())
        .ok_or_else(|| Error::new("dynamic view needs a member-entity"))?;
    let page = built.page;
    let (view, tx) = facade.with_group(&anchor, |_, _, model, tx| {
        let mut view = built.view.clone();
        model.complete_view(&mut view)?;
        Ok((view, tx.clone()))
    })?;
    let mut condition = built.condition.clone();
    let mut artifacts = Vec::new();
    if authorize {
        for member in &view.member_entities {
            artifacts.push(EntityArtifact::push(facade, &member.entity_name, "view", "list")?);
            // The filters come from the record that authorized the frame on top, so each member adds its own.
            condition = (crate::hooks::get().view_filters)(&view, condition);
        }
    }
    // As a view entity's read: the frame's held rows of its members, and of the records its condition names, are read
    // through shadowed tables, or written first (plans/archive/TX-Cache.md D5).
    let mut members: Vec<String> = view
        .member_entities
        .iter()
        .map(|member| member.entity_name.clone())
        .collect();
    members.extend(condition.iter().flat_map(Condition::exists_entities));
    let shadows = super::cache::member_shadows(facade, &members, &view.entity_name)?;
    let statement = facade.with_group(&anchor, |_, dialect, model, _| {
        select_view_with(
            &view,
            model,
            dialect,
            &FindValues,
            condition.as_ref(),
            &built.order,
            page,
            &SelectOptions {
                shadows: shadows.clone(),
                ..SelectOptions::default()
            },
        )
    })?;
    let columns = view_columns(&view);
    let watch = super::watch::rows::RowWatch::of_view(facade, &view);
    // no write is judged by a view that has no name
    super::watch::read::not_followed(facade, &anchor);
    Ok(PreparedView {
        watch,
        view,
        sql: statement.sql,
        params: statement.params,
        columns,
        tx,
        _artifacts: artifacts,
    })
}

/// [`run_code_view`] a row at a time through a database cursor, as Java iterates a DataDocument's view: `body` gets
/// each row as it is read, and no row is held after it. The cursor lives on the transaction's connection; with none
/// in place one is begun and committed at the end. `body` should not run another query on MySQL
/// ([`EntityFacade::streams_beside_queries`]).
pub(crate) fn each_code_view_row(
    facade: &EntityFacade,
    code: &CodeView,
    condition: Option<Condition>,
    order: Vec<OrderBy>,
    page: LimitOffset,
    body: &mut dyn FnMut(BTreeMap<String, Value>) -> Result<(), Error>,
) -> Result<(), Error> {
    let built = code_view_built(facade, code, condition, order, page)?;
    let mut prepared = prepare_view(facade, &built, false)?;
    let tx = prepared.tx.clone();
    let scope = if tx.in_transaction() {
        None
    } else {
        Some(tx.scope(None)?)
    };
    tx.with_own_connection(|conn| conn.open_stream(&prepared.sql, &prepared.params))?;
    after_statement(facade, &tx, false);
    let read = (|| loop {
        match tx.with_own_connection(|conn| conn.next_row())? {
            Some(row) => body(prepared.row(facade, row)?)?,
            None => return Ok(()),
        }
    })();
    let closed = tx.with_connection(|conn| {
        if conn.stream_open() {
            conn.close_stream()
        } else {
            Ok(())
        }
    });
    match scope {
        // dropped, the scope rolls back
        Some(scope) if read.is_ok() && closed.is_ok() => scope.commit()?,
        _ => {}
    }
    read.and(closed)
}

/// A view built in code: one primary member, then relationship members joined in order.
pub(crate) struct CodeView {
    pub(crate) name: String,
    pub(crate) primary_alias: String,
    pub(crate) primary_entity: String,
    /// Entity alias, the alias it joins from, the relationship name, and whether the join is optional.
    pub(crate) relationships: Vec<(String, String, String, bool)>,
    pub(crate) aliases: Vec<FieldAlias>,
}

/// A [`CodeView`] as a built view: its members joined in order and the conditions of the joins. Field names in
/// `condition` and `order` are alias names, or `entity_alias.field` through [`FieldRef::aliased`].
fn code_view_built(
    facade: &EntityFacade,
    code: &CodeView,
    condition: Option<Condition>,
    order: Vec<OrderBy>,
    page: LimitOffset,
) -> Result<BuiltView, Error> {
    let primary_name = facade.with_entity(&code.primary_entity, |entity, _, _| Ok(entity.full_name.clone()))?;
    let mut members = vec![MemberEntity::new(code.primary_alias.clone(), primary_name)];
    let mut conditions = Vec::new();
    for (alias, join_from, relationship, optional) in &code.relationships {
        push_relationship_member(
            facade,
            &mut members,
            &mut conditions,
            alias,
            join_from,
            relationship,
            *optional,
        )?;
    }
    conditions.extend(condition);
    let mut view = blank_view(&code.name);
    view.member_entities = members;
    view.aliases = code.aliases.clone();
    Ok(BuiltView {
        view,
        condition: and_all(conditions),
        order,
        page,
    })
}

/// Comma-separated order entries as Java `FieldOrderOptions` reads them. `alias.field` names a
/// member field of a view.
fn parse_order(value: &Value) -> Vec<OrderBy> {
    let text = match value {
        Value::List(items) => items.iter().map(text_of).collect::<Vec<_>>().join(","),
        other => text_of(other),
    };
    text.split(',')
        .filter_map(OrderBy::parse)
        .map(|mut entry| {
            entry.field = field_ref(&entry.field.name);
            entry
        })
        .collect()
}

fn destinations(full_name: &str, records: &[BTreeMap<String, Value>]) -> Result<Vec<(PathBuf, FileKind)>, Error> {
    let file = records.iter().find_map(|record| {
        record
            .get("file")
            .or_else(|| record.get("filename"))
            .map(text_of)
            .filter(|text| !text.is_empty())
    });
    let directory = records
        .iter()
        .find_map(|record| record.get("directory").map(text_of).filter(|text| !text.is_empty()));
    let specified = specified_kind(records)?;
    if let Some(path) = file {
        let kind = kind_from_extension(&path).or(specified).unwrap_or(FileKind::Xml);
        return Ok(vec![(PathBuf::from(path), kind)]);
    }
    let Some(directory) = directory else {
        return Err(Error::new("data writer needs a directory or file"));
    };
    let directory = PathBuf::from(directory);
    if directory.is_file() {
        return Err(Error::new(format!("Path {} is not a directory", directory.display())));
    }
    let kinds = match specified {
        Some(kind) => vec![kind],
        None => vec![FileKind::Xml, FileKind::Json, FileKind::Csv],
    };
    Ok(kinds
        .into_iter()
        .map(|kind| (directory.join(format!("{full_name}.{}", kind.extension())), kind))
        .collect())
}

fn specified_kind(records: &[BTreeMap<String, Value>]) -> Result<Option<FileKind>, Error> {
    for record in records {
        if let Some(value) = record.get("fileType") {
            return Ok(Some(parse_kind(&text_of(value))?));
        }
    }
    Ok(None)
}

fn parse_kind(text: &str) -> Result<FileKind, Error> {
    match text.trim().to_ascii_lowercase().as_str() {
        "xml" => Ok(FileKind::Xml),
        "json" => Ok(FileKind::Json),
        "csv" => Ok(FileKind::Csv),
        other => Err(Error::new(format!("fileType {other} is not XML, JSON, or CSV"))),
    }
}

fn kind_from_extension(path: &str) -> Option<FileKind> {
    let lower = path.to_ascii_lowercase();
    if lower.ends_with(".json") {
        Some(FileKind::Json)
    } else if lower.ends_with(".xml") {
        Some(FileKind::Xml)
    } else if lower.ends_with(".csv") {
        Some(FileKind::Csv)
    } else {
        None
    }
}

fn writer_levels(records: &[BTreeMap<String, Value>]) -> i64 {
    if let Some(value) = records.iter().find_map(|record| record.get("dependentLevels")) {
        if let Some(number) = value_i64(value) {
            return number;
        }
    }
    if records.iter().any(|record| flag_at(record, "dependents")) {
        2
    } else {
        0
    }
}

fn first_text(records: &[BTreeMap<String, Value>], key: &str) -> Option<String> {
    records.iter().find_map(|record| record.get(key).map(text_of))
}

fn render_xml(nodes: &[RecordNode], prefix: &str, iso: bool) -> String {
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<entity-facade-xml>\n");
    out.push_str(&xml_body(nodes, prefix, iso));
    out.push_str("</entity-facade-xml>\n\n");
    out
}

fn xml_body(nodes: &[RecordNode], prefix: &str, iso: bool) -> String {
    let mut out = String::new();
    for node in nodes {
        let element = node.entity_key.replace('#', "-");
        write_xml_node(&mut out, node, &element, 1, prefix, iso);
    }
    out
}

/// The records of one entity as the data writer writes them between the file's start and end: XML
/// elements, or JSON objects each followed by a comma, with dependents to `levels` or the `master`
/// definition. With the text, how many records it holds: as Java's writer, in XML each nested record counts too,
/// and in JSON each top record counts once. What the nested records of a full backup were written without is added to
/// `left_out`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn data_body(
    facade: &EntityFacade,
    entity_name: &str,
    records: &[crate::entity::FieldMap],
    json: bool,
    levels: i64,
    master: Option<&str>,
    prefix: &str,
    iso: bool,
    guard: RecordGuard,
    left_out: &mut LeftOut,
) -> Result<(String, u64), Error> {
    let mut nodes = Vec::with_capacity(records.len());
    let guard = GuardCache::new(guard);
    for record in records {
        nodes.push(render_record(
            facade,
            entity_name,
            record,
            levels,
            master,
            guard.as_ref(),
        )?);
    }
    if let Some(guard) = guard {
        for (name, count) in guard.left_out.into_inner() {
            *left_out.entry(name).or_default() += count;
        }
    }
    if !json {
        let count = nodes.iter().map(xml_record_count).sum();
        return Ok((xml_body(&nodes, prefix, iso), count));
    }
    let mut out = String::new();
    for node in &nodes {
        out.push_str("    ");
        write_json_node(&mut out, node, 4, iso);
        out.push_str(",\n");
    }
    Ok((out, nodes.len() as u64))
}

/// The record and the nested records written with it, as Java's `plainMapXmlWriter` counts them.
fn xml_record_count(node: &RecordNode) -> u64 {
    1 + node
        .nested
        .iter()
        .flat_map(|nested| nested.records.iter())
        .map(xml_record_count)
        .sum::<u64>()
}

/// One field as a CSV cell: base64 for bytes, ISO text for a date or time when `iso`, the CSV quoting, and with `guard` no
/// start of a formula.
pub(crate) fn csv_cell(out: &mut String, value: Option<&Value>, iso: bool, guard: bool) {
    let text = value.map(|value| scalar_string(value, iso)).unwrap_or_default();
    if guard {
        write_csv_field(out, &moqui_lib::string::csv_formula_guarded(&text));
    } else {
        write_csv_field(out, &text);
    }
}

/// Whether an entity CSV that is sent to the caller is written so that no cell starts a formula: the conf's `entity-facade`
/// `csv-formula-guard`, off by default, as the file is a data format to load back.
fn formula_guard_on() -> bool {
    (crate::hooks::get().conf_setting)("entity-facade", "csv-formula-guard").trim() == "true"
}

fn write_xml_node(out: &mut String, node: &RecordNode, element: &str, level: usize, prefix: &str, iso: bool) {
    let indent = "    ".repeat(level);
    // `EntityValueBase` puts the prefix on the open tag only and closes the bare element name.
    let element = element.replace('#', "-");
    let open_name = format!("{prefix}{element}");
    out.push_str(&indent);
    out.push('<');
    out.push_str(&open_name);
    let mut cdata = Vec::new();
    for (field, value) in &node.fields {
        let text = scalar_string(value, iso);
        let wide = matches!(value, Value::Bytes(_)) || text.contains('\n') || text.contains('\r') || text.len() > 255;
        if text.is_empty() {
            continue;
        }
        if wide {
            cdata.push((field.as_str(), text));
            continue;
        }
        out.push(' ');
        out.push_str(field);
        out.push_str("=\"");
        out.push_str(&encode_xml(&text));
        out.push('"');
    }
    let nested: Vec<&NestedRecords> = node.nested.iter().filter(|item| !item.records.is_empty()).collect();
    if cdata.is_empty() && nested.is_empty() {
        out.push_str("/>\n");
        return;
    }
    out.push_str(">\n");
    for (field, text) in cdata {
        out.push_str("        <");
        out.push_str(field);
        out.push_str("><![CDATA[");
        // A `]]>` in the text would close the section early; split it across two sections.
        out.push_str(&text.replace("]]>", "]]]]><![CDATA[>"));
        out.push_str("]]></");
        out.push_str(field);
        out.push_str(">\n");
    }
    for item in nested {
        let child_name = item.name.replace('#', "-");
        for child in &item.records {
            write_xml_node(out, child, &child_name, level + 1, prefix, iso);
        }
    }
    out.push_str(&indent);
    out.push_str("</");
    out.push_str(&element);
    out.push_str(">\n");
}

fn render_json(nodes: &[RecordNode], iso: bool) -> String {
    let mut out = String::from("[\n");
    for node in nodes {
        out.push_str("    ");
        write_json_node(&mut out, node, 4, iso);
        out.push_str(",\n");
    }
    out.push_str("]\n\n");
    out
}

fn write_json_node(out: &mut String, node: &RecordNode, indent: usize, iso: bool) {
    let pad = " ".repeat(indent);
    let inner = " ".repeat(indent + 4);
    out.push_str("{\n");
    let mut wrote = false;
    for (name, value) in &node.fields {
        if wrote {
            out.push_str(",\n");
        }
        wrote = true;
        out.push_str(&inner);
        out.push_str(&json_string(name));
        out.push_str(": ");
        write_field_json(out, value, iso);
    }
    for nested in &node.nested {
        if nested.records.is_empty() {
            continue;
        }
        if wrote {
            out.push_str(",\n");
        }
        wrote = true;
        out.push_str(&inner);
        out.push_str(&json_string(&nested.name));
        out.push_str(": ");
        if nested.one {
            write_json_node(out, &nested.records[0], indent + 4, iso);
        } else {
            out.push_str("[\n");
            for (index, child) in nested.records.iter().enumerate() {
                if index > 0 {
                    out.push_str(",\n");
                }
                out.push_str(&" ".repeat(indent + 8));
                write_json_node(out, child, indent + 8, iso);
            }
            out.push('\n');
            out.push_str(&inner);
            out.push(']');
        }
    }
    if wrote {
        out.push_str(",\n");
    }
    out.push_str(&inner);
    out.push_str("\"_entity\": ");
    write_field_json(out, &Value::string(&node.entity_key), false);
    out.push('\n');
    out.push_str(&pad);
    out.push('}');
}

fn write_field_json(out: &mut String, value: &Value, iso: bool) {
    if iso {
        match value {
            Value::Timestamp(timestamp) => {
                out.push_str(&json_string(&timestamp.to_string()));
                return;
            }
            Value::Date(date) => {
                out.push_str(&json_string(&date.to_string()));
                return;
            }
            Value::Time(time) => {
                out.push_str(&json_string(&format!("{time}Z")));
                return;
            }
            _ => {}
        }
    }
    write_json_value(out, value);
}

/// A web response's JSON, as Java's `ContextJavaUtil.jacksonMapper` writes it: indented as Jackson's default pretty
/// printer (`INDENT_OUTPUT`), a time stamp or date as epoch millis (`WRITE_DATES_AS_TIMESTAMPS`), and a time as
/// `HH:mm:ss` text, as Jackson's `SqlTimeSerializer`.
pub fn encode_json(value: &Value) -> String {
    let mut out = String::new();
    write_response_json(&mut out, value, 0);
    out
}

/// Jackson's `DefaultPrettyPrinter`: an object's entries on their own lines, two spaces deeper for each object they
/// are in (an array adds no depth), `"name" : value`; an array on one line, `[ a, b ]`; empty ones `{ }` and `[ ]`.
fn write_response_json(out: &mut String, value: &Value, depth: usize) {
    match value {
        Value::Timestamp(_) | Value::Date(_) => out.push_str(&to_plain_string(value)),
        Value::Time(time) => out.push_str(&json_string(&time.strftime("%H:%M:%S").to_string())),
        Value::List(items) if items.is_empty() => out.push_str("[ ]"),
        Value::List(items) => {
            out.push_str("[ ");
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_response_json(out, item, depth);
            }
            out.push_str(" ]");
        }
        Value::Map(map) if data_entries(map).next().is_none() => out.push_str("{ }"),
        Value::Map(map) => {
            out.push('{');
            for (index, (key, item)) in data_entries(map).enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push('\n');
                out.push_str(&"  ".repeat(depth + 1));
                out.push_str(&json_string(key));
                out.push_str(" : ");
                write_response_json(out, item, depth + 1);
            }
            out.push('\n');
            out.push_str(&"  ".repeat(depth));
            out.push('}');
        }
        Value::Object(_) => {
            if let Some(fields) = (crate::hooks::get().value_map)(value) {
                write_response_json(out, &Value::Map(fields), depth);
            } else if let Some(items) = (crate::hooks::get().value_items)(value) {
                write_response_json(out, &Value::List(items), depth);
            } else {
                write_json_value(out, value);
            }
        }
        other => write_json_value(out, other),
    }
}

fn write_json_value(out: &mut String, value: &Value) {
    match value {
        Value::Null => out.push_str("null"),
        Value::String(text) => out.push_str(&json_string(text)),
        Value::Bool(flag) => out.push_str(if *flag { "true" } else { "false" }),
        Value::I32(number) => out.push_str(&number.to_string()),
        Value::I64(number) => out.push_str(&number.to_string()),
        Value::F64(number) if number.is_finite() => out.push_str(&number.to_string()),
        Value::Decimal(number) => out.push_str(&number.to_string()),
        Value::Bytes(bytes) => out.push_str(&json_string(&STANDARD.encode(bytes))),
        Value::List(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                write_json_value(out, item);
            }
            out.push(']');
        }
        Value::Map(map) => {
            out.push('{');
            for (index, (key, item)) in data_entries(map).enumerate() {
                if index > 0 {
                    out.push_str(", ");
                }
                out.push_str(&json_string(key));
                out.push_str(": ");
                write_json_value(out, item);
            }
            out.push('}');
        }
        other => out.push_str(&json_string(&to_plain_string(other))),
    }
}

fn render_csv(snap: &EntitySnap, records: &[BTreeMap<String, Value>], iso: bool) -> String {
    let guard = formula_guard_on();
    let mut out = String::new();
    out.push_str(&snap.full_name);
    out.push_str(",export");
    for name in snap.pk_names() {
        out.push(',');
        out.push_str(name);
    }
    out.push('\n');
    for (index, name) in snap.fields.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str(name);
    }
    out.push('\n');
    for record in records {
        for (index, name) in snap.fields.iter().enumerate() {
            if index > 0 {
                out.push(',');
            }
            csv_cell(&mut out, record.get(name), iso, guard);
        }
        out.push('\n');
    }
    out
}

fn write_csv_field(out: &mut String, text: &str) {
    if text.contains(',') || text.contains('"') || text.contains('\n') || text.contains('\r') {
        out.push('"');
        out.push_str(&text.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(text);
    }
}

fn scalar_string(value: &Value, iso: bool) -> String {
    if iso {
        match value {
            Value::Timestamp(timestamp) => return timestamp.to_string(),
            Value::Date(date) => return date.to_string(),
            Value::Time(time) => return format!("{time}Z"),
            _ => {}
        }
    }
    match value {
        Value::Bytes(bytes) => STANDARD.encode(bytes),
        // a json field's document
        Value::Map(_) => moqui_lib::json::to_json(value).to_string(),
        other => to_plain_string(other),
    }
}

fn encode_xml(text: &str) -> String {
    let mut out = String::new();
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ if ch > '\u{7f}' => {
                out.push_str("&#");
                out.push_str(&u32::from(ch).to_string());
                out.push(';');
            }
            _ => out.push(ch),
        }
    }
    out
}

fn json_string(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ if ch.is_control() => {
                let code = u32::from(ch);
                out.push_str(&format!("\\u{code:04x}"));
            }
            _ => out.push(ch),
        }
    }
    out.push('"');
    out
}

/// A lib error with a context kind, which picks the HTTP status of a REST call.
fn kinded(kind: ErrorKind, message: impl Into<String>) -> Error {
    crate::error::Error::of_kind(kind, message).into()
}

fn load_snap(facade: &EntityFacade, name: &str) -> Result<EntitySnap, Error> {
    facade.with_entity(name, |entity, _, _| Ok(EntitySnap::from_entity(entity)))
}

fn dependent_levels(parameters: &BTreeMap<String, Value>) -> i64 {
    if let Some(number) = parameters.get("dependentLevels").and_then(value_i64) {
        return number;
    }
    if flag(parameters, "dependents") {
        2
    } else {
        0
    }
}

fn optional_text(parameters: &BTreeMap<String, Value>, key: &str) -> Option<String> {
    parameters.get(key).map(text_of).filter(|text| !text.is_empty())
}

fn flag(parameters: &BTreeMap<String, Value>, key: &str) -> bool {
    parameters.get(key).is_some_and(flag_value)
}

fn flag_at(record: &BTreeMap<String, Value>, key: &str) -> bool {
    record.get(key).is_some_and(flag_value)
}

fn flag_value(value: &Value) -> bool {
    match value {
        Value::Bool(flag) => *flag,
        Value::String(text) => matches!(text.as_str(), "true" | "Y" | "y" | "yes" | "YES"),
        _ => false,
    }
}

fn value_i64(value: &Value) -> Option<i64> {
    match basic_convert(value, "Long").value {
        Value::I64(number) => Some(number),
        _ => None,
    }
}

fn text_of(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => to_plain_string(other),
    }
}

fn is_control(key: &str) -> bool {
    matches!(
        key,
        "dependents"
            | "dependentLevels"
            | "master"
            | "masterNameInPath"
            | "path"
            | "pageIndex"
            | "pageSize"
            | "pageNoLimit"
            | "orderByField"
            | "directory"
            | "file"
            | "filename"
            | "fileType"
            | "prefix"
            | "isoDateTime"
            | "tableColumnNames"
            | "_entity"
            | "ec"
            | "authUsername"
            | "authPassword"
            | "member-entity"
            | "memberEntity"
            | "member-relationship"
            | "memberRelationship"
            | "alias"
            | "alias-all"
            | "aliasAll"
            | "condition"
            | "order-by"
            | "orderBy"
            | "limit"
            | "offset"
            | "view-entity"
            | "viewEntity"
    ) || key.ends_with("_op")
        || key.ends_with("_not")
        || key.ends_with("_ic")
        || key.ends_with("_from")
        || key.ends_with("_thru")
        || key.ends_with("_period")
}

fn param<'a>(parameters: &'a BTreeMap<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| parameters.get(*key))
}

fn map_get<'a>(value: &'a Value, keys: &[&str]) -> Option<&'a Value> {
    let Value::Map(map) = value else {
        return None;
    };
    keys.iter().find_map(|key| map.get(*key))
}

fn map_list(value: &Value) -> Vec<Value> {
    match value {
        Value::List(items) => items.clone(),
        Value::Map(_) => vec![value.clone()],
        _ => Vec::new(),
    }
}

fn optional_string(spec: &Value, keys: &[&str]) -> Option<String> {
    map_get(spec, keys).map(text_of).filter(|text| !text.is_empty())
}

fn req_string(spec: &Value, keys: &[&str], label: &str) -> Result<String, Error> {
    optional_string(spec, keys).ok_or_else(|| Error::new(format!("{label} is required")))
}

fn string_list(value: &Value) -> Vec<String> {
    match value {
        Value::List(items) => items.iter().map(text_of).filter(|text| !text.is_empty()).collect(),
        Value::String(text) => text
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect(),
        _ => Vec::new(),
    }
}

fn value_map(entries: Vec<(String, Value)>) -> Value {
    let stack = moqui_lib::context_stack::ContextStack::new();
    let frame = stack.shared_map();
    {
        let mut map = frame.borrow_mut();
        for (key, value) in entries {
            map.insert(key, value);
        }
    }
    drop(stack);
    Value::Map(match Rc::try_unwrap(frame) {
        Ok(cell) => cell.into_inner(),
        Err(frame) => frame.borrow().clone(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page_of(pairs: &[(&str, i64)]) -> Page {
        let parameters: BTreeMap<String, Value> = pairs
            .iter()
            .map(|(name, value)| (name.to_string(), Value::I64(*value)))
            .collect();
        let find = list_find(&crate::testing::open(), "moqui.basic.Enumeration", &parameters).unwrap();
        Page {
            limit: find.limit_value(),
            offset: find.offset_value(),
        }
    }

    /// Big-Reviews1 4.2: a dynamic view's condition takes the find operators, `contains` too, and refuses a name it does
    /// not know, which it used to take as `equals`.
    #[test]
    fn a_view_condition_takes_the_find_operators_and_refuses_another() {
        let item = |op: &str| {
            condition_item(&Value::Map(
                [("field", "description"), ("value", "50%"), ("op", op)]
                    .into_iter()
                    .map(|(key, text)| (key.to_string(), Value::string(text)))
                    .collect(),
            ))
        };
        assert_eq!(
            item("contains").unwrap(),
            Some(Condition::contains("description", Value::string("50%")))
        );
        assert_eq!(
            item("begins").unwrap(),
            Some(Condition::begins("description", Value::string("50%")))
        );
        assert_eq!(
            item("greater-than").unwrap(),
            Some(Condition::greater("description", Value::string("50%")))
        );
        let refused = item("sounds-like").unwrap_err();
        assert_eq!(ErrorKind::of(&refused), ErrorKind::BadRequest);
        assert!(refused.message().contains("sounds-like"), "{}", refused.message());
        let no_value = Value::Map(indexmap::IndexMap::from_iter([(
            "field".to_string(),
            Value::string("description"),
        )]));
        assert_eq!(condition_item(&no_value).unwrap(), None);
    }

    #[test]
    fn a_rest_page_is_capped_and_never_negative() {
        let page = page_of(&[("pageSize", i64::MAX), ("pageIndex", 2)]);
        assert_eq!(page.limit, Some(max_page_size()));
        assert_eq!(page.offset, Some(2 * max_page_size()));
        let page = page_of(&[("pageSize", 50), ("pageIndex", -3)]);
        assert_eq!((page.limit, page.offset), (Some(50), Some(0)));
        let page = page_of(&[("pageSize", -5), ("pageIndex", 4)]);
        assert_eq!((page.limit, page.offset), (Some(0), Some(0)));
        assert_eq!(page_of(&[]).limit, Some(100));
        let parameters = BTreeMap::from([("pageIndex".to_string(), Value::I64(i64::MAX))]);
        let page = page_of(&[("pageIndex", i64::MAX)]);
        assert_eq!(page.offset, Some(i64::MAX));
        let info = page_numbers(&page, &parameters, 10);
        assert_eq!((info.range_low, info.range_high), (i64::MAX, 10));
    }

    /// The text Java's `jacksonMapper` gives for the same map: Jackson's pretty printer, dates as millis numbers.
    #[test]
    fn response_json_is_indented_as_jackson_with_dates_as_millis() {
        let stamp: jiff::Timestamp = "2024-01-02T03:04:05.123Z".parse().unwrap();
        let date = jiff::civil::date(2024, 1, 2);
        let time = jiff::civil::time(3, 4, 5, 0);
        let child = Value::Map(indexmap::IndexMap::from_iter([
            ("c".to_string(), Value::I64(1)),
            ("d".to_string(), Value::List(vec![Value::I64(1), Value::I64(2)])),
        ]));
        let value = Value::Map(indexmap::IndexMap::from_iter([
            ("stamp".to_string(), Value::Timestamp(stamp)),
            (
                "before".to_string(),
                Value::Timestamp("1960-01-02T03:04:05Z".parse().unwrap()),
            ),
            ("date".to_string(), Value::Date(date)),
            ("time".to_string(), Value::Time(time)),
            ("rows".to_string(), Value::List(vec![child.clone(), Value::string("x")])),
            ("one".to_string(), child),
            ("none".to_string(), Value::List(Vec::new())),
            ("empty".to_string(), Value::Map(indexmap::IndexMap::default())),
            ("text".to_string(), Value::string("a\"b")),
            ("null".to_string(), Value::Null),
        ]));
        let expected = r#"{
  "stamp" : 1704164645123,
  "before" : -315521755000,
  "date" : 1704153600000,
  "time" : "03:04:05",
  "rows" : [ {
    "c" : 1,
    "d" : [ 1, 2 ]
  }, "x" ],
  "one" : {
    "c" : 1,
    "d" : [ 1, 2 ]
  },
  "none" : [ ],
  "empty" : { },
  "text" : "a\"b",
  "null" : null
}"#;
        assert_eq!(encode_json(&value), expected);
        assert_eq!(encode_json(&Value::List(Vec::new())), "[ ]");
    }
}
