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

//! One entity record and a list of records.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, RwLock};
use std::time::{SystemTime, UNIX_EPOCH};

use moqui_db::json_field;
use moqui_db::model::EntityDefinition;
use moqui_db::sql::{delete, insert, insert_if_missing, insert_or_update, update, Condition};
use moqui_lib::error::Error;
use moqui_lib::object::{basic_convert, to_plain_string, Value};
use moqui_lib::sync::{lock, read, write, RwLockReadGuard};

use super::cache::WriteGate;
use super::exec::{after_statement, execute_deferred_row_tx, execute_deferred_tx, execute_own_tx, pipelining};
use super::facade::EntityFacade;
use super::field_rw;
use super::load_feed::EcaRule;
use super::watch::written::{RowWrite, Was};

use super::{cache, fk, load_feed, sequence};

mod create_values;
mod documents;
mod grant_period;
mod row_lock;
mod write_filter;
use create_values::convert_fields;
use documents::{
    given_patch, gives_json, gives_keys, has_null_key, json_patches, rule_documents, set_document, written_patches,
    Before,
};
pub(crate) use documents::{json_fields, put_update, JsonFields};

/// The fields of a record by name. A name is shared, not copied: the rows of one read share each column's name, and a
/// copy of a map shares its names, as Java's entity values share interned field names.
pub type FieldMap = BTreeMap<Arc<str>, Value>;

/// Columns to set and, on a guarded update, the version required in the WHERE clause.
struct UpdateColumns {
    names: Vec<String>,
    expected_stamp: Option<Value>,
}

/// A field name as [`EntityValue::set`] takes it: text, copied once, or a name already shared, which is not copied.
pub trait IntoFieldName {
    fn name_str(&self) -> &str;

    fn into_field_name(self) -> Arc<str>;
}

impl IntoFieldName for &str {
    fn name_str(&self) -> &str {
        self
    }

    fn into_field_name(self) -> Arc<str> {
        Arc::from(self)
    }
}

impl IntoFieldName for String {
    fn name_str(&self) -> &str {
        self
    }

    fn into_field_name(self) -> Arc<str> {
        Arc::from(self)
    }
}

impl IntoFieldName for &String {
    fn name_str(&self) -> &str {
        self
    }

    fn into_field_name(self) -> Arc<str> {
        Arc::from(self.as_str())
    }
}

impl IntoFieldName for Arc<str> {
    fn name_str(&self) -> &str {
        self
    }

    fn into_field_name(self) -> Arc<str> {
        self
    }
}

impl IntoFieldName for &Arc<str> {
    fn name_str(&self) -> &str {
        self
    }

    fn into_field_name(self) -> Arc<str> {
        Arc::clone(self)
    }
}

/// `map` with its names as [`FieldMap`] names.
pub fn field_map(map: BTreeMap<String, Value>) -> FieldMap {
    map.into_iter().map(|(name, value)| (Arc::from(name), value)).collect()
}

/// `fields` with owned names, for a map that leaves the entity layer: service parameters, a script's map.
pub fn string_map(fields: &FieldMap) -> BTreeMap<String, Value> {
    fields
        .iter()
        .map(|(name, value)| (name.to_string(), value.clone()))
        .collect()
}

/// One entity value. Field values are [`Value`].
///
/// The fields are the stored values, decrypted. A value read from the database holds each `v2` value of an encrypted
/// field as it is stored, bound to the entity and key it was read under, and opens it when the field is read
/// ([`Self::get`], [`Self::fields`]): the entity cache keeps such values, so it holds ciphertext, and a find that never
/// reads an encrypted field decrypts nothing (plans/archive/Sealed-Secrets.md §3.5). What a read opened stays with that copy
/// of the value; a clone opens again. A value read by a find of an entity with localized fields also reads
/// those fields in the user's locale through [`Self::get_localized`] and [`Self::localized_fields`], as Java's
/// `get` and `getMap`, and a value of a view reads its `pq-expression` aliases there too; [`Self::get`],
/// [`Self::fields`] and every write use the stored values.
///
/// A value read from the database (a find, the entity cache or a refresh), or written to it since, keeps what each
/// field it sets held before, as Java's `dbValueMap`, so its update writes only the fields that changed and leaves a
/// field another transaction changed in between as that one wrote it. A value from [`EntityFacade::make_value`] that
/// was not written yet updates every field it holds. See [`Self::is_field_modified`].
#[derive(Clone, Debug)]
pub struct EntityValue {
    /// Shared. A clone does not copy the name.
    entity_name: Arc<str>,
    /// Shared until [`Self::set`] or [`Self::refresh`]. A cache hit clones the `Arc`.
    fields: Arc<FieldMap>,
    /// The entity's field names, sorted, on a value made to be written: [`Self::set`] of one of them shares the name.
    names: Option<EntityNames>,
    /// The entity's json fields: [`Self::set`] of one changes its keys, where another field takes the value given.
    json: JsonFields,
    /// The entity's localized fields, computed once and shared. Absent when the entity has none.
    l10n: Option<Arc<field_rw::L10nTargets>>,
    /// Created on the first localized read. A `set` replaces it so a clone keeps the old memo.
    l10n_memo: L10nMemo,
    read: ReadState,
    /// The fields that hold a `v2` value as stored, with the key each is bound to. Shared by clones and the cache.
    sealed: Option<Arc<Sealed>>,
    /// What this copy opened of [`Self::sealed`]. Not shared: a clone starts with nothing open.
    opened: Opened,
}

/// The encrypted fields of a value a find read whose `v2` values it holds as stored ([`field_rw::seal_read`]): the
/// facade that opens them (weak, so a cached value does not keep its facade), the entity, and by field the primary key
/// its value is bound to. It holds no plaintext.
#[derive(Clone)]
pub(crate) struct Sealed {
    facade: std::sync::Weak<super::facade::Inner>,
    entity: Arc<str>,
    fields: BTreeMap<Arc<str>, Arc<[String]>>,
}

impl std::fmt::Debug for Sealed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sealed")
            .field("fields", &self.fields.keys())
            .finish_non_exhaustive()
    }
}

/// A field a value holds as stored ([`EntityValue::sealed_field`]): its stored `v2` text and what it is bound to, for
/// a path that carries ciphertext rather than open it (an export, a replica; plans/archive/Sealed-Secrets.md §3.10).
#[derive(Debug, Clone, Copy)]
pub struct SealedField<'a> {
    /// The stored text, `v2:<keyId>:<nonce>:<ciphertext and tag>`.
    pub stored: &'a str,
    /// The entity the value was read from (for a view, the view: its alias names the member entity and field).
    pub entity: &'a str,
    /// The name the value holds the field by.
    pub name: &'a str,
    /// The primary key the value is bound to, as text, in the bound entity's key order.
    pub pk: &'a [String],
}

/// The fields a value opened: each sealed field once, and the whole map once [`EntityValue::fields`] is asked for.
/// Made on the first open and boxed, so a value that opens nothing (most of them) stays small.
#[derive(Default)]
struct Opened(OnceLock<Box<OpenedFields>>);

#[derive(Default)]
struct OpenedFields {
    fields: OnceLock<HashMap<Arc<str>, OnceLock<Value>>>,
    all: OnceLock<FieldMap>,
}

impl Opened {
    fn get(&self) -> &OpenedFields {
        self.0.get_or_init(Box::default)
    }
}

/// A clone opens again: what one copy opened is not handed to another, so a value the cache keeps never holds
/// plaintext a reader opened.
impl Clone for Opened {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Opened")
    }
}

/// The field names of an entity, sorted, shared by the values made of it: one pointer wide, as every value has one.
#[derive(Clone)]
struct EntityNames(Arc<Vec<Arc<str>>>);

impl std::fmt::Debug for EntityNames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "EntityNames({})", self.0.len())
    }
}

/// The localized reads of one value. Empty until the first [`EntityValue::get_localized`]. A clone shares them, and
/// reads the slot without a lock: a cache hit clones a value other threads clone too.
#[derive(Clone, Default)]
struct L10nMemo(OnceLock<Arc<Mutex<LocalizedReads>>>);

impl L10nMemo {
    fn get_or_init(&self) -> Arc<Mutex<LocalizedReads>> {
        Arc::clone(self.0.get_or_init(|| Arc::new(Mutex::new(HashMap::new()))))
    }

    /// Drop `field`'s remembered reads on this value only.
    fn replace_without(&mut self, field: &str) {
        let Some(memo) = self.0.get() else {
            return;
        };
        let kept: HashMap<_, _> = lock(memo)
            .iter()
            .filter(|((name, _), _)| *name != field)
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect();
        self.0 = OnceLock::from(Arc::new(Mutex::new(kept)));
    }
}

impl std::fmt::Debug for L10nMemo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("L10nMemo")
    }
}

/// What an [`EntityValue`] read from the database held before the caller changed it. Behind a lock so a write, which
/// takes the value by reference, can mark the value written; a clone has a copy of its own. Read-write, so the clones
/// of one cached value on several threads do not wait for each other.
#[derive(Default)]
struct ReadState(RwLock<Read>);

#[derive(Clone, Debug, Default)]
struct Read {
    /// Read from the database, or written to it since.
    from_db: bool,
    /// Each field set since the value was read or written, with what it held then (`None`: it held nothing).
    before: BTreeMap<Arc<str>, Option<Value>>,
    /// On an entity ECA rule's value of an update that filled in fields from the stored row, the fields the write's
    /// caller set ([`EntityValue::is_field_given`]).
    given: Option<Arc<BTreeSet<Arc<str>>>>,
    /// The `lastUpdatedStamp` the last create or update of this value wrote. A write takes the value by reference and
    /// cannot set the field, so the next update of the value writes with this one ([`EntityValue::write_fields`]): with
    /// optimistic locking it is the version the database holds. Boxed: every value carries the slot, and most never
    /// write.
    stamp: Option<Box<Value>>,
    /// The transaction frame it was read in, while pages are watched ([`EntityValue::read_in`]); 0 for one that is not
    /// known.
    frame: u64,
}

impl ReadState {
    fn read() -> Self {
        Self(RwLock::new(Read {
            from_db: true,
            before: BTreeMap::new(),
            given: None,
            stamp: None,
            frame: 0,
        }))
    }

    fn get(&self) -> RwLockReadGuard<'_, Read> {
        read(&self.0)
    }

    fn get_mut(&mut self) -> &mut Read {
        self.0.get_mut().unwrap_or_else(PoisonError::into_inner)
    }

    /// The value holds what the database does, as Java's `setSyncedWithDb` after a create or an update. `stamp` is the
    /// `lastUpdatedStamp` the write wrote, if it wrote one; a write that wrote nothing leaves the last one.
    fn synced(&self, stamp: Option<Value>) {
        let mut read = write(&self.0);
        read.from_db = true;
        read.before.clear();
        if let Some(stamp) = stamp {
            read.stamp = Some(Box::new(stamp));
        }
    }

    /// [`Self::synced`] after a write whose stamp is not known here (an upsert, an update probe), which no entity with
    /// optimistic locking takes: the value's own stamp is used again.
    fn synced_unknown_stamp(&self) {
        let mut read = write(&self.0);
        read.from_db = true;
        read.before.clear();
        read.stamp = None;
    }
}

impl Clone for ReadState {
    fn clone(&self) -> Self {
        Self(RwLock::new(self.get().clone()))
    }
}

impl std::fmt::Debug for ReadState {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        self.get().fmt(f)
    }
}

/// Two values are equal when they hold the same fields of the same entity, an encrypted one compared opened.
impl PartialEq for EntityValue {
    fn eq(&self, other: &Self) -> bool {
        if self.entity_name != other.entity_name {
            return false;
        }
        if self.sealed.is_none() && other.sealed.is_none() {
            return Arc::ptr_eq(&self.fields, &other.fields) || *self.fields == *other.fields;
        }
        self.fields() == other.fields()
    }
}

/// The localized fields of a value, and what each read in each locale, as Java's `localizedByLocaleByField`, and the
/// view's `pq-expression` aliases. A clone shares what was read until either one sets a field.
#[derive(Clone)]
struct Localizer {
    targets: Arc<field_rw::L10nTargets>,
    memo: Arc<Mutex<LocalizedReads>>,
}

/// What each localized read gave, keyed by field and locale.
type LocalizedReads = HashMap<(String, String), Option<Value>>;

impl std::fmt::Debug for Localizer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Localizer")
            .field("targets", &self.targets)
            .finish_non_exhaustive()
    }
}

/// A localized read that needs a lookup, or a `pq-expression` alias to evaluate, taken from the value so a caller that
/// holds the value behind a lock can let go of it before the lookup or the script runs. See
/// [`EntityValue::read_localized`].
pub struct LocalizedRead {
    l10n: Localizer,
    field: String,
    locale: String,
    /// The stored fields the lookup reads: the field itself and the primary key. Every stored field for an expression.
    fields: FieldMap,
    /// The entity and the expression of a `pq-expression` alias. Boxed, so a read that needs no lookup stays small.
    pq: Option<Box<(String, String)>>,
}

impl LocalizedRead {
    pub fn run(self, facade: &EntityFacade) -> Option<Value> {
        // An expression is not remembered: as Java's `get`, it runs on every read, since it may read more than the row.
        if let Some((entity_name, expression)) = self.pq.as_deref() {
            return Some(eval_pq_alias(entity_name, &self.field, expression, &self.fields));
        }
        let found = field_rw::localize_field(facade, &self.l10n.targets, &self.fields, &self.field, &self.locale);
        let out = found.clone().or_else(|| self.fields.get(self.field.as_str()).cloned());
        lock(&self.l10n.memo).insert((self.field, self.locale), found);
        out
    }

    /// [`LocalizedRead::run`] when it needs no find and no expression: the facade's memo holds the field. The read
    /// back when it needs one, to run (it runs no find and no script itself).
    pub fn run_memoized(self, facade: &EntityFacade) -> Result<Option<Value>, LocalizedRead> {
        if self.pq.is_some() {
            return Err(self);
        }
        let Some(found) =
            field_rw::localize_memoized(facade, &self.l10n.targets, &self.fields, &self.field, &self.locale)
        else {
            return Err(self);
        };
        let out = found.clone().or_else(|| self.fields.get(self.field.as_str()).cloned());
        lock(&self.l10n.memo).insert((self.field, self.locale), found);
        Ok(out)
    }
}

/// What the `UPDATE` that [`EntityFacade::create_or_update_value`] tries first did.
enum Probe {
    Updated,
    /// It matched no row.
    Missing,
    /// It was not run.
    NotTried,
}

/// A write [`EntityFacade::writes_unread`] considers, for its authorization.
#[derive(Clone, Copy)]
enum UnreadWrite {
    /// The UPDATE create-or-update tries first: when it matches no row the row is created, so it goes unread only where
    /// no authorization check applies.
    Update,
    /// One statement that creates or updates: also where both a create and an update are permitted.
    Upsert,
}

/// The one statement of [`EntityFacade::create_or_update_value`] where an upsert fits.
enum UnreadUpsert {
    /// `INSERT ... ON CONFLICT (pk) DO UPDATE` ([`moqui_db::sql::insert_or_update`]).
    Upsert,
    /// The value sets only the key: insert it, or do nothing ([`moqui_db::sql::insert_if_missing`]).
    IfMissing,
}

impl EntityValue {
    pub fn make(facade: &EntityFacade, entity_name: &str) -> Result<Self, Error> {
        let (entity_name, names, json) = facade.with_entity(entity_name, |entity, dialect, _| {
            if entity.is_view {
                return Ok((Arc::from(entity.full_name.as_str()), None, None));
            }
            let shape = super::sql_cache::read_shape(facade, entity, dialect)?;
            Ok((
                Arc::clone(&shape.full_name),
                Some(EntityNames(Arc::clone(&shape.names))),
                shape.json.clone(),
            ))
        })?;
        Ok(Self {
            entity_name,
            fields: Arc::new(BTreeMap::new()),
            names,
            json,
            l10n: None,
            l10n_memo: L10nMemo::default(),
            read: ReadState::default(),
            sealed: None,
            opened: Opened::default(),
        })
    }

    /// [`Self::from_fields`], for the tests in moqui-core.
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn from_read_fields(entity_name: Arc<str>, fields: FieldMap) -> Self {
        Self::from_fields(entity_name, fields)
    }

    /// A value read from the database or the entity cache. The rows of one read share `entity_name`.
    pub(crate) fn from_fields(entity_name: Arc<str>, fields: FieldMap) -> Self {
        Self {
            entity_name,
            fields: Arc::new(fields),
            names: None,
            json: None,
            l10n: None,
            l10n_memo: L10nMemo::default(),
            read: ReadState::read(),
            sealed: None,
            opened: Opened::default(),
        }
    }

    /// The value knowing the json fields of its entity ([`json_fields`]).
    pub(crate) fn with_json(mut self, json: &JsonFields) -> Self {
        self.json.clone_from(json);
        self
    }

    fn is_json(&self, field: &str) -> bool {
        self.json
            .as_deref()
            .is_some_and(|names| names.iter().any(|name| **name == *field))
    }

    /// The value with each field in `sealed` held as stored, opened by `facade` when it is read
    /// ([`field_rw::seal_read`]).
    pub(crate) fn with_sealed(mut self, facade: &EntityFacade, sealed: Vec<field_rw::SealedRead>) -> Self {
        if sealed.is_empty() {
            return self;
        }
        self.sealed = Some(Arc::new(Sealed {
            facade: Arc::downgrade(&facade.inner),
            entity: Arc::clone(&self.entity_name),
            fields: sealed.into_iter().map(|read| (read.name, read.pk)).collect(),
        }));
        self.opened = Opened::default();
        self
    }

    /// [`Self::from_fields`] for a row the transaction cache keeps: the value shares it until a `set`.
    pub(crate) fn from_shared(entity_name: Arc<str>, fields: Arc<FieldMap>) -> Self {
        Self {
            entity_name,
            fields,
            names: None,
            json: None,
            l10n: None,
            l10n_memo: L10nMemo::default(),
            read: ReadState::read(),
            sealed: None,
            opened: Opened::default(),
        }
    }

    /// The field map, each field opened, moved out when this value is the only owner and holds nothing sealed.
    pub(crate) fn into_fields(self) -> FieldMap {
        if self.sealed.as_deref().is_some_and(|sealed| !sealed.fields.is_empty()) {
            return self.fields().clone();
        }
        Arc::try_unwrap(self.fields).unwrap_or_else(|fields| (*fields).clone())
    }

    /// The fields as the value holds them, as the entity cache keeps them: an encrypted field read from the database as
    /// its stored `v2` text. For the tests; every reader opens them ([`Self::fields`]).
    #[cfg(any(test, feature = "test-support"))]
    #[doc(hidden)]
    pub fn stored_fields(&self) -> &FieldMap {
        &self.fields
    }

    /// `field` as stored, when the value holds it sealed ([`Self::sealed_field`]'s doc), with what its value is bound
    /// to; `None` for a field it holds opened (any field not read from the database as `v2`).
    pub fn sealed_field(&self, field: &str) -> Option<SealedField<'_>> {
        let sealed = self.sealed.as_deref()?;
        let (name, pk) = sealed.fields.get_key_value(field)?;
        let stored = self.fields.get(field)?.as_str()?;
        Some(SealedField {
            stored,
            entity: &sealed.entity,
            name,
            pk,
        })
    }

    /// The text of sealed field `field`, opened once for this copy of the value.
    fn open(&self, sealed: &Sealed, field: &str, pk: &[String]) -> &Value {
        let slots = self.opened.get().fields.get_or_init(|| {
            sealed
                .fields
                .keys()
                .map(|name| (Arc::clone(name), OnceLock::new()))
                .collect()
        });
        let opened = || {
            let stored = self.fields.get(field).and_then(Value::as_str).unwrap_or_default();
            match sealed.facade.upgrade() {
                Some(inner) => field_rw::open_sealed(&EntityFacade { inner }, &sealed.entity, field, stored, pk),
                None => Value::string(field_rw::decrypt_failed()),
            }
        };
        match slots.get(field) {
            Some(slot) => slot.get_or_init(opened),
            // not reached: the slots are made of the sealed fields, which a `set` drops together with the slots
            None => self.fields.get(field).unwrap_or(&Value::Null),
        }
    }

    /// Whether `other` still shares this value's field map. A `set` or `refresh` on either one ends that.
    #[cfg(test)]
    pub(crate) fn shares_fields(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.fields, &other.fields)
    }

    /// Remember `targets` for a later localized read. The per-value memo waits until that read.
    pub(crate) fn with_l10n(mut self, targets: Option<&Arc<field_rw::L10nTargets>>) -> Self {
        self.l10n = targets.cloned();
        self.l10n_memo = L10nMemo::default();
        self
    }

    pub fn entity_name(&self) -> &str {
        &self.entity_name
    }

    /// The stored value of `field`, an encrypted one opened ([`Self`]'s doc).
    pub fn get(&self, field: &str) -> Option<&Value> {
        let value = self.fields.get(field)?;
        let Some(sealed) = self.sealed.as_deref() else {
            return Some(value);
        };
        match sealed.fields.get(field) {
            Some(pk) => Some(self.open(sealed, field, pk)),
            None => Some(value),
        }
    }

    /// Whether `field` is encrypted and its stored value did not open, so [`Self::get`] answers the placeholder
    /// ([`field_rw::is_decrypt_failed`]): not a value to check anything against, sign with, or send.
    pub fn is_unreadable(&self, field: &str) -> bool {
        self.get(field)
            .and_then(Value::as_str)
            .is_some_and(field_rw::is_decrypt_failed)
    }

    /// The text of `field`, a secret about to be used (compared with, signed with, sent to another system); `None` when
    /// the row has none, or an empty one. Every use of a secret reads it here, so one that did not open is never used
    /// in its place.
    ///
    /// # Errors
    ///
    /// The stored value did not open ([`Self::is_unreadable`]). The error names the field, the entity and the row (by
    /// the primary key a `v2` value is bound to), never the value.
    pub fn secret_text(&self, field: &str) -> Result<Option<String>, Error> {
        let text = self.get(field).map(to_plain_string).unwrap_or_default();
        if !field_rw::is_decrypt_failed(&text) {
            return Ok((!text.is_empty()).then_some(text));
        }
        let pk = self
            .sealed
            .as_deref()
            .and_then(|sealed| sealed.fields.get(field))
            .map(|pk| format!(" {}", pk.join("::")))
            .unwrap_or_default();
        Err(Error::new(format!(
            "the {field} of {}{pk} could not be decrypted, so it is not used; the server's log says why",
            self.entity_name
        )))
    }

    /// Java's `get`: `field` in the user's locale when it is a localized field, the value of its expression when it is a
    /// `pq-expression` alias of a view, else the stored value. A lookup is made once per field and locale; an expression
    /// runs on every read.
    pub fn get_localized(&self, facade: &EntityFacade, field: &str) -> Option<Value> {
        match self.read_localized(facade, field) {
            Ok(value) => value,
            Err(read) => read.run(facade),
        }
    }

    /// Whether `field` reads localized or is a `pq-expression` alias, so a caller can skip finding the facade for every
    /// other field.
    pub fn localizes(&self, field: &str) -> bool {
        self.l10n
            .as_deref()
            .is_some_and(|l10n| l10n.has(field) || l10n.pq_expression(field).is_some())
    }

    /// Whether `name` is a `pq-expression` alias of the value's view.
    pub fn is_pq_alias(&self, name: &str) -> bool {
        self.l10n
            .as_deref()
            .is_some_and(|l10n| l10n.pq_expression(name).is_some())
    }

    /// Whether any field reads localized, or the view has a `pq-expression` alias.
    pub fn has_l10n(&self) -> bool {
        self.l10n.is_some()
    }

    /// `field` as [`Self::get_localized`] reads it when that needs no lookup; otherwise the lookup or the expression to
    /// run.
    pub fn read_localized(&self, facade: &EntityFacade, field: &str) -> Result<Option<Value>, LocalizedRead> {
        let stored = self.get(field).cloned();
        let Some(targets) = self.l10n.as_ref() else {
            return Ok(stored);
        };
        if field_rw::raw_read() || !self.localizes(field) {
            return Ok(stored);
        }
        let l10n = Localizer {
            targets: Arc::clone(targets),
            memo: self.l10n_memo.get_or_init(),
        };
        // As Java, the expression reads the stored fields, not the localized ones; but not the encrypted ones or
        // password material, so an expression cannot show them in clear.
        if let Some(expression) = targets.pq_expression(field) {
            return Err(LocalizedRead {
                l10n,
                field: field.to_string(),
                locale: String::new(),
                fields: self
                    .fields
                    .iter()
                    .filter(|(name, _)| !targets.pq_hides(name))
                    .map(|(name, value)| (Arc::clone(name), value.clone()))
                    .collect(),
                pq: Some(Box::new((self.entity_name.to_string(), expression.to_string()))),
            });
        }
        let locale = field_rw::current_locale(facade);
        let key = (field.to_string(), locale);
        if let Some(known) = lock(&l10n.memo).get(&key) {
            return Ok(known.clone().or(stored));
        }
        let (field, locale) = key;
        let fields = l10n
            .targets
            .read_columns(&field)
            .filter_map(|name| {
                let (name, _) = self.fields.get_key_value(name)?;
                Some((Arc::clone(name), self.get(name)?.clone()))
            })
            .collect();
        Err(LocalizedRead {
            l10n,
            field,
            locale,
            fields,
            pq: None,
        })
    }

    /// Java's `getMap`: every field held, the localized ones in the user's locale, and a view's `pq-expression` aliases.
    pub fn localized_fields(&self, facade: &EntityFacade) -> FieldMap {
        self.localize(facade, self.fields().clone(), &|_| false)
    }

    /// `out`, fields of this value, with its localized fields and `pq-expression` aliases as [`Self::localized_fields`]
    /// has them, but those `without` names.
    pub(crate) fn localize(
        &self,
        facade: &EntityFacade,
        mut out: FieldMap,
        without: &dyn Fn(&str) -> bool,
    ) -> FieldMap {
        let Some(l10n) = self.l10n.as_deref() else {
            return out;
        };
        for column in l10n.columns().chain(l10n.pq_names()).filter(|name| !without(name)) {
            if let Some(value) = self.get_localized(facade, column) {
                out.insert(Arc::from(column), value);
            }
        }
        out
    }

    /// Set a field. On a value read from the database the first set of a field keeps what it held, as Java's `put`
    /// keeps it in `dbValueMap`, for [`Self::is_field_modified`]. A map given to a json field that holds one changes the
    /// keys it has and leaves the others, as an update does, and a null changes nothing; a key given as null stays in
    /// the map, null, until it is written.
    pub fn set(&mut self, field: impl IntoFieldName, value: Value) {
        // A name the value holds, or one of its entity's, is shared rather than copied.
        let shared = self
            .fields
            .get_key_value(field.name_str())
            .map(|(name, _)| Arc::clone(name))
            .or_else(|| {
                let names = &self.names.as_ref()?.0;
                let at = names.binary_search_by(|name| (**name).cmp(field.name_str())).ok()?;
                Some(Arc::clone(&names[at]))
            });
        let field = shared.unwrap_or_else(|| field.into_field_name());
        let first = {
            let read = self.read.get();
            read.from_db && !read.before.contains_key(&*field)
        };
        let json = self.is_json(&field);
        if first {
            // what it held, opened: the update compares it with what it is set to
            let mut held = self.get(&field).cloned();
            if json && held.as_ref().is_some_and(has_null_key) {
                // a key an earlier write removed
                held = held.map(|held| json_field::merge(None, &held));
                Arc::make_mut(&mut self.fields).insert(field.clone(), held.clone().unwrap_or(Value::Null));
            }
            self.read.get_mut().before.insert(field.clone(), held);
        }
        self.l10n_memo.replace_without(&field);
        if let Some(sealed) = self.sealed.as_mut() {
            if sealed.fields.contains_key(&*field) {
                Arc::make_mut(sealed).fields.remove(&*field);
            }
        }
        self.opened = Opened::default();
        let fields = Arc::make_mut(&mut self.fields);
        let value = if json {
            set_document(&field, fields.get(&*field), value)
        } else {
            value
        };
        fields.insert(field, value);
    }

    /// Every field, an encrypted one opened ([`Self`]'s doc).
    pub fn fields(&self) -> &FieldMap {
        let Some(sealed) = self.sealed.as_deref().filter(|sealed| !sealed.fields.is_empty()) else {
            return &self.fields;
        };
        self.opened.get().all.get_or_init(|| {
            let mut all = (*self.fields).clone();
            for (name, pk) in &sealed.fields {
                if self.fields.contains_key(name) {
                    all.insert(Arc::clone(name), self.open(sealed, name, pk).clone());
                }
            }
            all
        })
    }

    /// Java's `isFieldModified`: whether `field` changed, so an update writes it. On a value not read from the
    /// database, every field it holds. On one read from the database or written since, a field set to something
    /// other than what it held then (compared as an update compares, a number by value) or set when it held nothing.
    pub fn is_field_modified(&self, field: &str) -> bool {
        let Some(value) = self.get(field) else {
            return false;
        };
        let read = self.read.get();
        if !read.from_db {
            return true;
        }
        match read.before.get(field) {
            None => false,
            Some(None) => true,
            Some(Some(old)) => is_changed(old, value),
        }
    }

    /// The keys of `customFields` a find selected by name (`customFields.weight`), each a field of its own.
    pub fn custom_field_keys(&self) -> impl Iterator<Item = (&Arc<str>, &Value)> {
        const KEYS: &str = "customFields.";
        self.fields
            .range::<str, _>((std::ops::Bound::Included(KEYS), std::ops::Bound::Unbounded))
            .take_while(|(name, _)| name.starts_with(KEYS))
    }

    /// Whether the code that holds the value set `field`, to what it held or to something else: on a value not read from
    /// the database each field it holds, on one read from it or written since each field set since then. On an entity
    /// ECA rule's value of an update, the fields the write's caller set, not those the update filled in from the stored
    /// row ([`Self::set_given`]). [`Self::is_field_modified`] tells a change; this tells a value given again, as a secret
    /// entered again with a new address is (plans/archive/Security-Review-Low.md SEC-TLS-116).
    pub fn is_field_given(&self, field: &str) -> bool {
        if !self.fields.contains_key(field) {
            return false;
        }
        let read = self.read.get();
        match &read.given {
            Some(given) => given.contains(field),
            None => !read.from_db || read.before.contains_key(field),
        }
    }

    /// Mark the fields of this value its write's caller set ([`Self::is_field_given`]): an entity ECA rule's value of an
    /// update that filled in the others from the stored row.
    pub fn set_given(&mut self, given: Arc<BTreeSet<Arc<str>>>) {
        self.read.get_mut().given = Some(given);
    }

    /// Java's `isModified`: whether any field changed (see [`Self::is_field_modified`]).
    pub fn is_modified(&self) -> bool {
        let read = self.read.get();
        if !read.from_db {
            return !self.fields.is_empty();
        }
        read.before.iter().any(|(name, old)| match (old, self.get(name)) {
            (_, None) => false,
            (None, Some(_)) => true,
            (Some(old), Some(value)) => is_changed(old, value),
        })
    }

    /// Java's `getOriginalDbValue`: what `field` held when the value was read from the database or last written, or
    /// what it holds when it was not set since.
    pub fn original_db_value(&self, field: &str) -> Option<Value> {
        match self.read.get().before.get(field) {
            Some(old) => old.clone(),
            None => self.get(field).cloned(),
        }
    }

    /// What each field set since the value was read or written held then; `None` when the value was not read from
    /// the database, so that an update writes every field it holds.
    pub(crate) fn read_before(&self) -> Option<Before> {
        let read = self.read.get();
        read.from_db
            .then(|| Before::new(read.before.clone(), Some(read.frame).filter(|frame| *frame != 0)))
    }

    /// The value was read by a query in the transaction frame `frame`, of the database that is written. A write in that frame
    /// may go by what it holds of the fields it leaves; for any other the row may be another one by then.
    pub(crate) fn read_in(mut self, frame: u64) -> Self {
        self.read.get_mut().frame = frame;
        self
    }

    /// Whether it was read so in the frame `frame`.
    pub(crate) fn was_read_in(&self, frame: Option<u64>) -> bool {
        frame.is_some_and(|frame| self.read.get().frame == frame)
    }

    /// The fields a write of this value writes: [`Self::fields`], with the `lastUpdatedStamp` its last create or update
    /// wrote in place of the one it holds, unless the caller set the stamp since. So a value created or updated, then
    /// changed and updated again, carries the version the database holds, as Java sets it on the value.
    fn write_fields(&self) -> Cow<'_, FieldMap> {
        match self.written_stamp() {
            Some(stamp) => {
                let mut fields = self.fields().clone();
                fields.insert(Arc::from(STAMP), stamp);
                Cow::Owned(fields)
            }
            None => Cow::Borrowed(self.fields()),
        }
    }

    /// The `lastUpdatedStamp` the last create or update of this value wrote, when the value holds another and the
    /// caller did not set it since ([`Self::write_fields`]).
    fn written_stamp(&self) -> Option<Value> {
        let read = self.read.get();
        let stamp = read.stamp.as_deref().filter(|_| !read.before.contains_key(STAMP))?;
        (self.fields.get(STAMP) != Some(stamp)).then(|| stamp.clone())
    }

    /// `written`, a copy of this value taken for a write, was written: what it held is what the database holds now. A
    /// field set on this value since the copy was taken (by an ECA rule during the write) stays modified. The
    /// `lastUpdatedStamp` the write wrote is put on this value, unless it set another stamp since the copy was taken.
    pub fn note_written(&mut self, written: &EntityValue) {
        // compared opened: a field this value holds sealed and the copy written holds opened is the same field
        let changed: Vec<(Arc<str>, Option<Value>)> = self
            .fields
            .keys()
            .filter_map(|name| {
                let was = written.get(name);
                (was != self.get(name)).then(|| (Arc::clone(name), was.cloned()))
            })
            .collect();
        let stamp = written.read.get().stamp.as_deref().cloned();
        // a removed key of a json field stays null until its write
        for name in self.json.clone().iter().flat_map(|names| names.iter()) {
            if changed.iter().any(|(changed, _)| changed == name) {
                continue;
            }
            if let Some(document) = self.fields.get(name).filter(|document| has_null_key(document)) {
                let document = json_field::merge(None, document);
                Arc::make_mut(&mut self.fields).insert(Arc::clone(name), document);
            }
        }
        let read = self.read.get_mut();
        read.from_db = true;
        read.before.clear();
        read.before.extend(changed);
        let Some(stamp) = stamp else {
            return;
        };
        read.stamp = Some(Box::new(stamp.clone()));
        if !read.before.contains_key(STAMP) {
            Arc::make_mut(&mut self.fields).insert(Arc::from(STAMP), stamp);
            self.opened = Opened::default();
        }
    }

    /// Insert the value. It then holds what the database does: a later update writes only the fields set after.
    pub fn create(&self, facade: &EntityFacade) -> Result<(), Error> {
        facade.create_value(self)
    }

    /// Java's `update`: write the fields that changed (see [`Self::is_field_modified`]), and nothing when none did.
    pub fn update(&self, facade: &EntityFacade) -> Result<(), Error> {
        facade.update_value(self)
    }

    pub fn delete(&self, facade: &EntityFacade) -> Result<(), Error> {
        facade.delete_value(self)
    }

    pub fn refresh(&mut self, facade: &EntityFacade) -> Result<(), Error> {
        let fresh = facade.refresh_value(&self.entity_name, &self.fields)?;
        self.read = fresh.read;
        self.fields = fresh.fields;
        self.sealed = fresh.sealed;
        self.opened = Opened::default();
        self.l10n_memo = L10nMemo::default();
        Ok(())
    }

    pub fn create_or_update(&self, facade: &EntityFacade) -> Result<(), Error> {
        facade.create_or_update_value(self)
    }

    /// Create the row unless its primary key is there: true when this created it. A concurrent transaction inserting
    /// the same key is waited for, and its row counts as there once it commits (one statement that does not fail on
    /// the key, [`moqui_db::sql::insert_if_missing`]); where the database has no such statement, a key that is there
    /// fails as [`Self::create`] does.
    pub fn create_if_missing(&self, facade: &EntityFacade) -> Result<bool, Error> {
        facade.create_if_missing(self)
    }

    /// Set the first primary key from the in-memory sequence bank.
    pub fn set_sequenced_id_primary(&mut self, facade: &EntityFacade) -> Result<(), Error> {
        let (field, id) = sequence::assign_primary(facade, &self.entity_name, &self.fields)?;
        self.set(field, Value::string(id));
        Ok(())
    }

    /// Set the last primary key to the next padded integer among rows with the other keys.
    pub fn set_sequenced_id_secondary(&mut self, facade: &EntityFacade) -> Result<(), Error> {
        let (field, id) = facade.next_secondary_id(&self.entity_name, &self.fields)?;
        self.set(field, Value::string(id));
        Ok(())
    }
}

/// A find result. Rust callers filter and sort it with the slice and iterator methods; the Java `EntityList` helpers
/// scripts call (`filterByDate`, `getPartialList`, `first`) are in the script runtime's list.
#[derive(Clone, Debug, PartialEq)]
pub struct EntityList {
    values: Vec<EntityValue>,
}

impl EntityList {
    pub fn new(values: Vec<EntityValue>) -> Self {
        Self { values }
    }

    pub fn len(&self) -> usize {
        self.values.len()
    }

    pub fn is_empty(&self) -> bool {
        self.values.is_empty()
    }

    pub fn get(&self, index: usize) -> Option<&EntityValue> {
        self.values.get(index)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &EntityValue> {
        self.values.iter()
    }

    pub fn values(&self) -> &[EntityValue] {
        &self.values
    }
    pub fn into_values(self) -> Vec<EntityValue> {
        self.values
    }
}

impl EntityFacade {
    /// Run a single-row write of `entity_name` that entity ECA rules match in a transaction when none is in place, so
    /// the rules and the write are one unit and a rule's row lock (a guard serializing on its parent) has a transaction
    /// to hold it. A write with no rule, or inside a transaction, runs as it is.
    fn with_rule_transaction<T>(
        &self,
        entity_name: &str,
        operations: &[&str],
        write: impl FnOnce() -> Result<T, Error>,
    ) -> Result<T, Error> {
        let ruled = crate::hooks::entered()
            && operations
                .iter()
                .any(|operation| !load_feed::match_rules_with(self, entity_name, operation).is_empty());
        if !ruled {
            return write();
        }
        let tx = self.transactions_for(entity_name)?;
        if tx.in_transaction() {
            return write();
        }
        tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, write)
    }

    /// Insert `value`, which then holds what the database does (see [`EntityValue::is_field_modified`]).
    pub fn create_value(&self, value: &EntityValue) -> Result<(), Error> {
        self.with_rule_transaction(&value.entity_name, &["create"], || {
            let mut stack = HashSet::new();
            let stamp = self.insert_record(value, &mut stack)?;
            value.read.synced(stamp);
            Ok(())
        })
    }

    /// Java's `update`: write the fields of `value` that changed since it was read or written, or every field it
    /// holds when it was not read; then it holds what the database does.
    pub fn update_value(&self, value: &EntityValue) -> Result<(), Error> {
        self.with_rule_transaction(&value.entity_name, &["update"], || {
            let before = value.read_before();
            let stamp = self.write_update(&value.entity_name, &value.write_fields(), None, before.as_ref())?;
            value.read.synced(stamp);
            Ok(())
        })
    }

    pub fn delete_value(&self, value: &EntityValue) -> Result<(), Error> {
        self.delete_value_counted(value).map(|_| ())
    }

    /// [`Self::delete_value`] with the number of rows the delete removed: 0 when the row was already gone, as when
    /// another transaction deleted it first. A delete the transaction cache holds counts as 1.
    ///
    /// Where the user's entity filters refuse a write, the delete by key of a row that is not there is an error, unless
    /// `value` was read from the database: the same one as for a row outside the filters, so it does not tell that such
    /// a row exists.
    pub fn delete_value_counted(&self, value: &EntityValue) -> Result<u64, Error> {
        self.with_rule_transaction(&value.entity_name, &["delete"], || self.write_delete(value, false))
    }

    /// [`Self::delete_value`] of a row past its retention, the one delete a create-only entity takes
    /// ([`crate::entity::EntityFind::purge_create_only`]).
    pub(crate) fn delete_retained(&self, value: &EntityValue) -> Result<(), Error> {
        self.with_rule_transaction(&value.entity_name, &["delete"], || {
            self.write_delete(value, true).map(|_| ())
        })
    }

    /// Java's `createOrUpdate`: update the row when it is there, as [`Self::update_value`] (a value read from the
    /// database writes only the fields that changed), else create it with every field the value holds.
    ///
    /// Concurrent calls for one new key all succeed and leave one row (Parity-Diffs, atomic create-or-update; Java's
    /// insert fails on the key). Where nothing depends on whether the write creates or updates
    /// ([`Self::unread_upsert`]), a value not read from the database is written in one statement that does either:
    /// `INSERT ... ON CONFLICT (pk) DO UPDATE`, or on MySQL `ON DUPLICATE KEY UPDATE`. Otherwise the row is looked for
    /// first, and the create does not fail when another transaction creates the same key between the look and the
    /// insert ([`Self::create_if_missing`]): the row it created is then updated.
    pub fn create_or_update_value(&self, value: &EntityValue) -> Result<(), Error> {
        self.with_rule_transaction(&value.entity_name, &["create", "update"], || {
            self.create_or_update_inner(value)
        })
    }

    fn create_or_update_inner(&self, value: &EntityValue) -> Result<(), Error> {
        let before = value.read_before();
        // As Java, fill primary-key defaults first.
        let mut copy = value.clone();
        let defaults = self.apply_field_defaults(&copy.entity_name, copy.fields())?;
        let keys = self.pk_map(&copy.entity_name, &defaults)?;
        let fields = Arc::make_mut(&mut copy.fields);
        fields.extend(keys.clone());
        if let Some(stamp) = value.written_stamp() {
            fields.insert(Arc::from(STAMP), stamp);
        }
        // what `fields` opened before the keys went in is read again
        copy.opened = Opened::default();
        // Opt in to Java's read-first create-or-update; keep the upsert or UPDATE-first by default.
        let read_first = moqui_lib::env::get_prop_or_env("create-or-update") == "true";
        let upsert = if read_first || before.is_some() {
            None
        } else {
            self.unread_upsert(&copy.entity_name, copy.fields())?
        };
        match upsert {
            Some(UnreadUpsert::Upsert) => {
                let entity_name = Arc::clone(&copy.entity_name);
                self.upsert_record(&entity_name, copy.into_fields())?;
                value.read.synced_unknown_stamp();
                return Ok(());
            }
            // A row that is there already holds the key, and an update would write nothing else.
            Some(UnreadUpsert::IfMissing) => {
                self.create_if_missing(&copy)?;
                value.read.synced(copy.read.get().stamp.as_deref().cloned());
                return Ok(());
            }
            None => {}
        }
        // Rust then tries one UPDATE by primary key, for a row that is probably there: an `update` hit when it
        // updates the row, the Rust-only `update-probe` when it matches none. Otherwise as Java: refresh a clone
        // before choosing the write.
        let probe = if read_first {
            Probe::NotTried
        } else {
            self.update_if_exists(&copy.entity_name, copy.fields(), before.as_ref())?
        };
        match probe {
            Probe::Updated => {
                value.read.synced_unknown_stamp();
                return Ok(());
            }
            // The update just saw no row in this transaction, which is what a refresh would read now.
            Probe::Missing => {
                let stamp = self.create_else_update(&copy, &keys, before.as_ref())?;
                value.read.synced(stamp);
                return Ok(());
            }
            Probe::NotTried => {}
        }
        let stored = {
            // Java refreshes a throwaway clone without accessing its localized fields.
            let _raw = super::field_rw::RawReadGuard::enter();
            self.refresh_by_pk(&copy.entity_name, &keys)?
        };
        // The row just read is the one the update would read again, in the same transaction.
        let stamp = match stored {
            Some(row) => self.write_update(
                &copy.entity_name,
                copy.fields(),
                Some(row.into_fields()),
                before.as_ref(),
            )?,
            None => self.create_else_update(&copy, &keys, before.as_ref())?,
        };
        value.read.synced(stamp);
        Ok(())
    }

    /// The create of [`Self::create_or_update_value`] for a row it found missing ([`Self::create_if_missing`]), and
    /// when another transaction created the row since, the update of it as a create-or-update that found it. On MySQL
    /// the insert's `ON DUPLICATE KEY UPDATE` also takes a conflict on another unique index, where no row has this key:
    /// the row is read first (in a transaction a locking read, which sees the other transaction's row at any isolation
    /// level) so that case fails as the conflict it is, not as an update of a missing row. The `lastUpdatedStamp` it
    /// wrote, if it wrote one.
    fn create_else_update(
        &self,
        copy: &EntityValue,
        keys: &FieldMap,
        before: Option<&Before>,
    ) -> Result<Option<Value>, Error> {
        if self.create_if_missing(copy)? {
            return Ok(copy.read.get().stamp.as_deref().cloned());
        }
        let mysql = self.with_entity(&copy.entity_name, |_, dialect, _| Ok(moqui_db::sql::is_mysql(dialect)))?;
        let known = if mysql {
            // Outside a transaction each statement commits on its own, so a plain read sees the other row.
            let in_transaction = self.transactions_for(&copy.entity_name)?.in_transaction();
            let _raw = super::field_rw::RawReadGuard::enter();
            let mut find = self
                .find(&copy.entity_name)?
                .use_cache(false)
                .for_update(in_transaction);
            for (field, value) in keys {
                find = find.eq(field, value.clone());
            }
            let Some(row) = find.one_internal("refresh")? else {
                let keys = keys
                    .iter()
                    .map(|(name, value)| format!("{name}={}", moqui_lib::object::to_plain_string(value)))
                    .collect::<Vec<_>>()
                    .join(", ");
                return Err(Error::new(format!(
                    "Could not create [{}: {keys}]: another row has the same value of a unique index",
                    copy.entity_name
                )));
            };
            Some(row.into_fields())
        } else {
            None
        };
        self.write_update(&copy.entity_name, copy.fields(), known, before)
    }

    /// The create of [`Self::create_or_update_value`] for a row it found missing: insert it, or, when another
    /// transaction inserted the same primary key since (or is inserting it, which Postgres waits for), write nothing
    /// and return false, so the caller updates that row. One statement that does not fail on the key
    /// ([`moqui_db::sql::insert_if_missing`]), as a failed insert aborts a Postgres transaction and the facade sets no
    /// savepoints. A conflict leaves no create behind: no audit log, data feed touch, cache clear or run-after ECA rule;
    /// a run-before `create` rule has already run. Where the database has no such statement, or a data load sends its
    /// writes without waiting for the count, this is [`Self::create_value`], which fails on the key as Java's does.
    fn create_if_missing(&self, value: &EntityValue) -> Result<bool, Error> {
        let atomic = self.with_entity(&value.entity_name, |_, dialect, _| {
            Ok(moqui_db::sql::supports_insert_if_missing(dialect))
        })? && !pipelining(&self.transactions_for(&value.entity_name)?);
        if !atomic {
            self.create_value(value)?;
            return Ok(true);
        }
        let mut stack = HashSet::new();
        stack.insert(value.entity_name.to_string());
        let written = self.insert_prepared(value, &mut stack, "create-if-missing")?;
        let inserted = written.rows > 0;
        if inserted {
            value.read.synced(written.stamp);
        }
        Ok(inserted)
    }

    /// Insert `value`; the `lastUpdatedStamp` the insert wrote, if the entity has one.
    pub(crate) fn insert_record(
        &self,
        value: &EntityValue,
        stack: &mut HashSet<String>,
    ) -> Result<Option<Value>, Error> {
        if !stack.insert(value.entity_name.to_string()) {
            return Err(Error::new(format!("foreign key cycle at {}", value.entity_name)));
        }
        let result = self
            .insert_prepared(value, stack, "create")
            .map(|written| written.stamp);
        stack.remove(value.entity_name.as_ref());
        result
    }

    /// `operation` is `create`, or `create-if-missing` for [`Self::create_if_missing`]; the rows it inserted.
    fn insert_prepared(
        &self,
        value: &EntityValue,
        stack: &mut HashSet<String>,
        operation: &str,
    ) -> Result<Written, Error> {
        let mut owned = if self.with_entity(&value.entity_name, |entity, _, _| Ok(has_field_defaults(entity)))? {
            self.apply_field_defaults(&value.entity_name, value.fields())?
        } else {
            value.fields().clone()
        };
        super::field_rw::name_transaction(self, &value.entity_name, &mut owned)?;
        let plain = self.normalize_values(&value.entity_name, owned, false)?;
        self.require_pk(&value.entity_name, &plain)?;
        fk::enforce(self, &value.entity_name, &plain, stack)?;
        self.reject_view(&value.entity_name, "create")?;
        self.finish_write(&value.entity_name, operation, plain, None, None, None, None, None)
    }

    /// Fill the fields an entity definition gives a `default`, as Java's `checkSetFieldDefaults` on create.
    pub fn apply_field_defaults(&self, entity_name: &str, values: &FieldMap) -> Result<FieldMap, Error> {
        self.fill_field_defaults(entity_name, values, DefaultFields::All, None)
    }

    /// Java's `checkSetFieldDefaults`: each field of `which` with a `default` whose value is empty (null or `""`, as
    /// `ObjectUtilities.isEmpty`) takes the default's value. The value is the one in `values`, or, when `values` leaves
    /// the field out, the one in `stored`. The default is an expression, evaluated with the `stored` fields and then
    /// the `values` in the context; a null result leaves the field as it was. An empty field that a trusted snapshot
    /// gives is unknown in its source and stays so ([`WriteSwitches::preserve_source_stamps`]): its default would name
    /// the import's own user or time.
    ///
    /// [`WriteSwitches::preserve_source_stamps`]: crate::entity::WriteSwitches::preserve_source_stamps
    fn fill_field_defaults(
        &self,
        entity_name: &str,
        values: &FieldMap,
        which: DefaultFields,
        stored: Option<&FieldMap>,
    ) -> Result<FieldMap, Error> {
        let defaults = self.with_entity(entity_name, |entity, _, _| {
            Ok(entity
                .fields
                .iter()
                .filter(|field| !field.is_creation_stamp())
                .filter(|field| match which {
                    DefaultFields::All => true,
                    DefaultFields::Pk => field.is_pk,
                    DefaultFields::NonPk => !field.is_pk,
                })
                .filter_map(|field| {
                    let default = field
                        .default_value
                        .as_deref()
                        .map(str::trim)
                        .filter(|d| !d.is_empty())?;
                    Some((field.name.clone(), FieldDefault::parse(entity, default)))
                })
                .collect::<Vec<_>>())
        })?;
        let imported = crate::entity::WriteSwitches::current().preserve_source_stamps;
        let mut out = values.clone();
        for (name, default) in defaults {
            if imported && values.contains_key(name.as_str()) {
                continue;
            }
            let current = out
                .get(name.as_str())
                .or_else(|| stored.and_then(|row| row.get(name.as_str())));
            if current.is_some_and(|value| !moqui_lib::object::is_empty(value)) {
                continue;
            }
            let value = match default {
                FieldDefault::Literal(value) => Some(value),
                FieldDefault::Field(other) => out
                    .get(other.as_str())
                    .or_else(|| stored.and_then(|row| row.get(other.as_str())))
                    .cloned(),
                // the execution context's effective time, as the Groovy default expression read it
                FieldDefault::NowTimestamp => Some(crate::hooks::now_effective_value()),
                FieldDefault::UserId => (crate::hooks::get().user_id)().map(Value::string),
                // An update must identify the existing row. Never allocate a fresh key for it.
                FieldDefault::PrimarySequence(sequence_name) if matches!(which, DefaultFields::All) => Some(
                    Value::string(sequence::sequenced_id_primary(self, &sequence_name, None, None)?),
                ),
                FieldDefault::PrimarySequence(_) => None,
                FieldDefault::Expression(expression) => {
                    Some(eval_field_default(&expression, &out, stored).map_err(|err| {
                        Error::new(format!(
                            "Error evaluating default [{expression}] of field {name} on entity {entity_name}: {err}"
                        ))
                    })?)
                }
            };
            if let Some(value) = value.filter(|value| !value.is_null()) {
                out.insert(Arc::from(name), value);
            }
        }
        Ok(out)
    }

    /// Java's `update`. The primary key defaults are filled first. When the entity needs the stored row (see
    /// [`update_reads_row`]) it is read, or taken from `known` when the caller just read it, and the update then writes
    /// only the fields that differ from it, and nothing when none do. See [`Self::update_columns`]. A json field given is
    /// a merge patch: its keys are changed, and every other key of the row stays, also one another transaction changes.
    ///
    /// `before` is what each field a value read from the database set since held then
    /// ([`EntityValue::read_before`]). With it the update writes only the fields that changed from that (and those a
    /// field default or a run-before ECA rule fills), so a field another transaction changed since the read is left as
    /// it wrote it; with no change it writes nothing and reads no row. With none (a value that was not read), and with a
    /// changed primary key ([`Self::same_row`]), it writes every field `values` holds.
    fn write_update(
        &self,
        entity_name: &str,
        values: &FieldMap,
        known: Option<FieldMap>,
        before: Option<&Before>,
    ) -> Result<Option<Value>, Error> {
        self.reject_view(entity_name, "update")?;
        // as the caller set them, for the ECA rules
        let set = before;
        let before = self.same_row(entity_name, values, before)?;
        let (has_defaults, json, reads_row, guarded) = self.with_entity(entity_name, |entity, _, _| {
            let json = gives_json(entity, values, before);
            Ok((
                has_field_defaults(entity),
                json,
                update_reads_row(entity, json),
                entity.optimistic_lock,
            ))
        })?;
        let rules = load_feed::match_rules_with(self, entity_name, "update");
        // A value read and not set since has nothing to write, unless a default or a run-before rule sets a field.
        let untouched = before.is_some_and(|before| before.is_empty()) && !has_defaults && rules.is_empty();
        // Decided before missing fields are filled from the current row: its stamp is not the caller's version.
        let no_version = guarded && !untouched && values.get(STAMP).is_none_or(Value::is_null);
        let reads_row = !untouched
            && (reads_row
                || load_feed::feed_wants_old(self, entity_name)
                || (crate::hooks::get().judges_update)(entity_name));
        // The fields the caller set, for the ECA rules ([`EntityValue::is_field_given`]): each one set since a
        // value was read, else each one it holds; not a default, nor a stored field the update fills in below.
        let given: Option<BTreeSet<Arc<str>>> = (!rules.is_empty()).then(|| match set {
            Some(set) => set.keys().cloned().collect(),
            None => values.keys().cloned().collect(),
        });
        let mut values = if has_defaults {
            self.fill_field_defaults(entity_name, values, DefaultFields::Pk, None)?
        } else {
            values.clone()
        };
        let stored = if reads_row {
            match known {
                Some(row) => Some(row),
                None => {
                    let keys = self.pk_map(entity_name, &values)?;
                    let _raw = super::field_rw::RawReadGuard::enter();
                    let found = self.refresh_by_pk(entity_name, &keys)?;
                    if found.is_none() {
                        self.check_unread_row(entity_name, &keys)?;
                    }
                    found.map(|row| row.into_fields())
                }
            }
        } else {
            None
        };
        // A caller with no version may update only a row that has none either: one written without a stamp (raw SQL, an
        // import that kept the source's empty stamp), which can have no other version.
        if no_version
            && stored
                .as_ref()
                .and_then(|row| row.get(STAMP))
                .is_some_and(|stamp| !stamp.is_null())
        {
            return Err(crate::error::Error::of_kind(
                crate::error::ErrorKind::Validation,
                format!("{STAMP} is required to update {entity_name}"),
            )
            .into());
        }
        let unfilled = (has_defaults && before.is_some()).then(|| values.clone());
        if has_defaults {
            values = self.fill_field_defaults(entity_name, &values, DefaultFields::NonPk, stored.as_ref())?;
        }
        // Keep `values` when a default may have filled a field; otherwise move the map into the conversion.
        let mut plain = if has_defaults {
            self.normalize_values(entity_name, values.clone(), true)?
        } else {
            let owned = std::mem::take(&mut values);
            self.normalize_values(entity_name, owned, true)?
        };
        let (mut modified, patches) = self.with_entity(entity_name, |entity, _, _| {
            let modified = before.map(|before| modified_fields(entity, before, &plain));
            Ok((modified, json_patches(entity, before, &mut plain)))
        })?;
        // A field a default filled changed too, as Java's `checkSetFieldDefaults` puts it on the value.
        if let (Some(modified), Some(unfilled)) = (modified.as_mut(), unfilled) {
            for (name, value) in &values {
                if unfilled.get(name) != Some(value) {
                    modified.insert(name.clone());
                }
            }
        }
        let stored = match stored {
            // As Java's `setDbValueMap`, the value takes each stored field it does not set. A value read from the
            // database takes the stored value of each field it did not change too, so the ECA rules, the cache and the
            // data feed see the row as this update leaves it.
            Some(row) => {
                for (name, value) in &row {
                    plain.entry(name.clone()).or_insert_with(|| value.clone());
                }
                if let Some(modified) = &modified {
                    take_unmodified(&mut plain, &row, modified);
                }
                for (name, patch) in patches {
                    let document = json_field::merge_patches(row.get(&name), &patch);
                    plain.insert(name, document);
                }
                Some(row)
            }
            None if json => return Err(Error::new(self.missing_update(entity_name, &plain))),
            // As Java, a row that is not there leaves the value compared with itself: only what a run-before rule sets
            // is written.
            None if guarded && reads_row => return Err(Error::new(self.missing_update(entity_name, &plain))),
            None if reads_row => Some(plain.clone()),
            None => None,
        };
        self.finish_write(
            entity_name,
            "update",
            plain,
            Some(rules),
            stored,
            modified.as_ref(),
            given.as_ref(),
            before,
        )
        .map(|written| written.stamp)
    }

    /// `before` of an update with these `values`, when they still name the row that was read. `None` when a primary key
    /// field is another value now, or was not read: the values are for another row, which gets each field they hold. One
    /// set to what it was, in whatever type, or changed and set back, is no change.
    fn same_row<'b>(
        &self,
        entity_name: &str,
        values: &FieldMap,
        before: Option<&'b Before>,
    ) -> Result<Option<&'b Before>, Error> {
        let Some(before) = before.filter(|before| !before.is_empty()) else {
            return Ok(before);
        };
        self.with_entity(entity_name, |entity, _, _| {
            // both in the field's type, as a value may hold one as it was given
            let typed = |name: &Arc<str>, value: &Value| {
                let fields = FieldMap::from([(Arc::clone(name), value.clone())]);
                Ok::<_, Error>(convert_fields(entity, fields, None::<fn() -> Value>)?.remove(name))
            };
            for name in entity.pk_field_names() {
                let (Some((name, old)), Some(value)) = (before.get_key_value(name), values.get(name)) else {
                    continue;
                };
                let same = match old {
                    Some(old) => match (typed(name, old)?, typed(name, value)?) {
                        (Some(old), Some(value)) => !is_changed(&old, &value),
                        _ => false,
                    },
                    None => false,
                };
                if !same {
                    return Ok(None);
                }
            }
            Ok(Some(before))
        })
    }

    /// The columns an update writes, after its run-before ECA rules, as Java's `update`; `None` when it writes nothing.
    ///
    /// Only the fields in `modified` are written when it is given (a value read from the database: the fields that
    /// changed); every non-PK field of `plain` otherwise. With a `stored` row only those that differ from it are. A
    /// `lastUpdatedStamp` in `plain` is kept only when it differs from a stored non-null one, or with no stored row
    /// when `modified` has it (the caller changed a non-null stamp it read); otherwise it is set to the transaction
    /// start time. Nothing is written when no other field would be. A create-only field that would change is an
    /// error, as is, with optimistic locking, a `lastUpdatedStamp` that is not the stored one.
    fn update_columns(
        &self,
        entity_name: &str,
        stored: Option<&FieldMap>,
        plain: &mut FieldMap,
        modified: Option<&BTreeSet<Arc<str>>>,
    ) -> Result<Option<UpdateColumns>, Error> {
        let (mut columns, kept_stamp, create_only, lock_digits, has_stamp) =
            self.with_entity(entity_name, |entity, dialect, _| {
                let mut columns = Vec::new();
                let mut kept_stamp = false;
                let mut create_only = Vec::new();
                for field in entity
                    .fields
                    .iter()
                    .filter(|field| !field.is_pk && !field.is_creation_stamp())
                {
                    let Some(value) = plain.get(field.name.as_str()) else {
                        continue;
                    };
                    if modified.is_some_and(|modified| !modified.contains(field.name.as_str())) {
                        continue;
                    }
                    let old = stored.map(|row| row.get(field.name.as_str()).unwrap_or(&Value::Null));
                    if field.name == STAMP {
                        match old {
                            Some(old) if !old.is_null() && !same_field_value(old, value) => kept_stamp = true,
                            None if modified.is_some() => kept_stamp = true,
                            _ => continue,
                        }
                    } else if old.is_some_and(|old| same_field_value(old, value)) {
                        continue;
                    }
                    columns.push(field.name.clone());
                    // As Java, the stamp counts here only when the caller changed it; the one the update sets does not.
                    if field.create_only {
                        create_only.push(field.name.clone());
                    }
                }
                Ok((
                    columns,
                    kept_stamp,
                    create_only,
                    entity.optimistic_lock.then(|| dialect.timestamp_digits().unwrap_or(3)),
                    entity.field(STAMP).is_some(),
                ))
            })?;
        let expected = match lock_digits {
            Some(_) if stored.is_some() => match stored.and_then(|row| row.get(STAMP)) {
                Some(previous @ Value::Timestamp(_)) => {
                    if plain.get(STAMP) != Some(previous) {
                        return Err(stale_version(entity_name));
                    }
                    Some(previous.clone())
                }
                // A row with no stamp yet: the update is guarded on its stamp still being null.
                None | Some(Value::Null) => {
                    if plain.get(STAMP).is_some_and(|stamp| !stamp.is_null()) {
                        return Err(stale_version(entity_name));
                    }
                    Some(Value::Null)
                }
                Some(_) => {
                    return Err(Error::new(format!(
                        "{entity_name} has no stored {STAMP} for optimistic locking"
                    )))
                }
            },
            _ => None,
        };
        if columns.is_empty() || (columns.len() == 1 && kept_stamp) {
            return Ok(None);
        }
        let full_name = || self.with_entity(entity_name, |entity, _, _| Ok(entity.full_name.clone()));
        if !create_only.is_empty() {
            return Err(Error::new(format!(
                "Cannot update create-only (immutable) fields [{}] on entity {}",
                create_only.join(", "),
                full_name()?
            )));
        }
        // A trusted snapshot resolves cyclic references after both rows exist. This
        // completes the original insert. Never suppress an optimistic version advance.
        let historical = lock_digits.is_none() && crate::entity::WriteSwitches::current().keep_update_stamps;
        if has_stamp && !kept_stamp && !historical {
            let mut stamp = self.write_stamp(entity_name);
            if let (Some(digits), Some(Value::Timestamp(previous)), Value::Timestamp(now)) =
                (lock_digits, &expected, &mut stamp)
            {
                // Advance at least one database tick, even on a second save in the same transaction.
                let tick = 10_i64.pow(u32::from(3_u8.saturating_sub(digits)));
                let next = previous.as_millisecond() + tick;
                if now.as_millisecond() < next {
                    *now = jiff::Timestamp::from_millisecond(next)
                        .map_err(|_| Error::new(format!("Cannot advance {entity_name}.{STAMP}")))?;
                }
            }
            plain.insert(Arc::from(STAMP), stamp);
            columns.push(STAMP.to_string());
        }
        Ok(Some(UpdateColumns {
            names: columns,
            expected_stamp: expected,
        }))
    }

    /// The first step of [`Self::create_or_update_value`]: one `UPDATE` by primary key, for a row that is probably
    /// there. [`Probe::Updated`] when it updated a row, [`Probe::Missing`] when it matched none, so the row is created.
    /// [`Probe::NotTried`] when nothing was run and the caller must take the find-then-write path: this write is one
    /// where an update without a prior read could differ from the find-then-write path.
    ///
    /// Those are: an ECA rule matches `update` (it must not run for a row that turns out to be new), the update reads
    /// the stored row first (an audit-logged, create-only or defaulted field, optimistic locking, or a data feed
    /// document: see [`update_reads_row`]), the dialect does not report matched rows (only Postgres does; MySQL
    /// counts changed rows), a transaction cache or simulation is in use (a write there is held, not run),
    /// authorization is on (an update checks `update`, a new row checks `create`), or the update has no column to
    /// set. Foreign key checks belong to create only, and the path that follows a miss is the unchanged one, so they
    /// are not skipped. A probe that updates no row leaves no feed touch, cache clear, or ECA run behind.
    ///
    /// `before` is as for [`Self::write_update`]: a value read from the database sets only the fields that changed.
    fn update_if_exists(&self, entity_name: &str, values: &FieldMap, before: Option<&Before>) -> Result<Probe, Error> {
        let before = self.same_row(entity_name, values, before)?;
        let json = self.with_entity(entity_name, |entity, _, _| Ok(gives_json(entity, values, before)))?;
        if !self.writes_unread(
            entity_name,
            |dialect| dialect.name == "postgres",
            UnreadWrite::Update,
            json,
        )? {
            return Ok(Probe::NotTried);
        }
        let plain = self.normalize_values(entity_name, values.clone(), true)?;
        // The columns as `update_columns` finds them with no stored row: every non-PK field (of those that changed, for
        // a value read from the database) but the stamp it sets.
        let (has_columns, modified) = self.with_entity(entity_name, |entity, _, _| {
            let modified = before.map(|before| modified_fields(entity, before, &plain));
            let has_columns = present_columns(entity, &plain, true, true)
                .into_iter()
                .any(|column| column != STAMP && modified.as_ref().is_none_or(|modified| modified.contains(column)));
            Ok((has_columns, modified))
        })?;
        if !has_columns {
            return Ok(Probe::NotTried);
        }
        let rules = load_feed::match_rules_with(self, entity_name, "update");
        if !rules.is_empty() {
            return Ok(Probe::NotTried);
        }
        let updated = self.finish_write(
            entity_name,
            "update-probe",
            plain,
            Some(rules),
            None,
            modified.as_ref(),
            None,
            before,
        )?;
        Ok(if updated.rows > 0 {
            Probe::Updated
        } else {
            Probe::Missing
        })
    }

    // A key-only delete has no creation history. Keep stamps from a row read, never invent them.
    fn delete_fields(&self, name: &str, fields: FieldMap) -> Result<FieldMap, Error> {
        self.with_entity(name, |entity, _, _| {
            convert_fields(entity, fields, None::<fn() -> Value>)
        })
    }

    fn write_delete(&self, value: &EntityValue, retained: bool) -> Result<u64, Error> {
        let entity_name = &*value.entity_name;
        let mut plain = self.delete_fields(entity_name, value.fields().clone())?;
        self.reject_view(entity_name, "delete")?;
        self.with_entity(entity_name, |entity, _, _| {
            if entity.create_only && !retained {
                return Err(Error::new(format!(
                    "Entity {} is create-only (immutable), cannot be deleted.",
                    entity.full_name
                )));
            }
            field_rw::drop_unopened(entity, &mut plain);
            Ok(())
        })?;
        let before = value.read_before();
        let operation = if before.is_none() { "delete-by-key" } else { "delete" };
        self.finish_write(entity_name, operation, plain, None, None, None, None, before.as_ref())
            .map(|written| written.rows)
    }

    /// Delete the rows a bulk delete read by key in as few statements as the bind limits allow
    /// (plans/archive/High-Level-Review.md HL-033): `DELETE ... WHERE pk IN (...)`, or for a composite key an OR of each row's
    /// key, at most [`DELETE_IN_ITEMS`] rows and [`DELETE_BINDS`] values to a statement. What [`Self::finish_write`] does
    /// for each row is done once for the chunk where it is the same for every row: the authorization check and the
    /// artifact hit, the entity-changed notice, the table check, and one sweep of the caches and one cluster
    /// invalidation for all the keys ([`cache::on_delete_keys`]); the data feed and the lock tracking note each key.
    /// The statement is not kept in the statement cache: its text varies with the number of rows. Out: the rows the
    /// statements removed, which is fewer than `rows` when another transaction deleted one first, as a row's delete
    /// counts 0 then. `None`, with nothing deleted, when a sim or a transaction cache would hold the deletes: the caller
    /// deletes row by row. The caller makes sure no ECA rule runs and the data feed keeps no values for the deletes
    /// (the rows hold only their keys), and that the entity does not refer to itself.
    ///
    /// `retained` is a purge of rows past their retention, the one delete a create-only entity takes
    /// ([`crate::entity::EntityFind::purge_create_only`]).
    pub(crate) fn delete_keys(
        &self,
        entity_name: &str,
        rows: &[EntityValue],
        retained: bool,
    ) -> Result<Option<u64>, Error> {
        if rows.is_empty() {
            return Ok(Some(0));
        }
        self.reject_view(entity_name, "delete")?;
        self.with_entity(entity_name, |entity, _, _| {
            if entity.create_only && !retained {
                return Err(Error::new(format!(
                    "Entity {} is create-only (immutable), cannot be deleted.",
                    entity.full_name
                )));
            }
            Ok(())
        })?;
        if !cache::writes_direct(self, entity_name, "delete")? {
            return Ok(None);
        }
        // Declared first, so it drops last: the authorization cache is invalidated after the write.
        let _note = WriteNote(self, entity_name);
        let _artifact = EntityArtifact::push(self, entity_name, "delete", "delete")?;
        let tx = self.transactions_for(entity_name)?;
        let mut keys: Vec<Arc<FieldMap>> = Vec::with_capacity(rows.len());
        for row in rows {
            let key = self.with_entity(entity_name, |entity, _, _| pk_values(entity, &row.fields))?;
            keys.push(Arc::new(self.normalize_values(entity_name, key, true)?));
        }
        if tx.lock_track_enabled() {
            for key in &keys {
                let pk = key
                    .iter()
                    .map(|(name, value)| format!("{name}={}", moqui_lib::object::to_plain_string(value)))
                    .collect::<Vec<_>>()
                    .join(",");
                tx.note_entity_lock(entity_name, &pk);
            }
        }
        let filter = self.write_filter(entity_name);
        self.check_table_runtime(entity_name);
        let mut sealed: Vec<FieldMap> = Vec::with_capacity(keys.len());
        for key in &keys {
            sealed.push(
                self.seal_values(entity_name, "delete", Cow::Borrowed(&**key), None)?
                    .into_owned(),
            );
        }
        let run = |filter: Option<&write_filter::WriteFilter>| {
            let statements = self.with_group(entity_name, |entity, dialect, _, _| {
                keys_conditions(entity, &sealed)?
                    .into_iter()
                    .map(|keys| match filter {
                        Some(filter) => filter.held_to(keys),
                        None => keys,
                    })
                    .map(|condition| delete(entity, dialect, Some(&condition)))
                    .collect::<Result<Vec<_>, Error>>()
            })?;
            let mut affected = 0_u64;
            for statement in &statements {
                affected = affected.saturating_add(execute_own_tx(&tx, &statement.sql, &statement.params)?);
            }
            Ok::<_, Error>(affected)
        };
        let told = || {
            // As Java's `EntityCache`, a cache clear or cluster publish that fails is logged; the deletes already ran.
            if let Err(err) = cache::on_delete_keys(self, entity_name, &keys, rows) {
                tracing::error!(error = %err, "Could not clear or publish the cache for the deletes of {entity_name}");
            }
        };
        // With no transaction the rows of the statements before one that fails are gone for good.
        let mut affected = run(filter.as_ref()).inspect_err(|_| told())?;
        // The rows inside the filters are deleted by now, as when each is deleted alone, so what follows is done for
        // them before a refusal of the others is returned.
        let mut refused = None;
        if let Some(filter) = filter.filter(|_| usize::try_from(affected).is_ok_and(|affected| affected < keys.len())) {
            match self.undeleted_rows(entity_name, &filter, &keys) {
                Ok(true) => affected = affected.saturating_add(run(None).inspect_err(|_| told())?),
                Ok(false) => {}
                Err(err) => refused = Some(err),
            }
        }
        told();
        for key in &keys {
            load_feed::note_touch(self, entity_name, "delete", Some(key), None);
        }
        after_statement(self, &tx, true);
        match refused {
            Some(err) => Err(err),
            None => Ok(Some(affected)),
        }
    }

    /// Whether a write of `entity_name` may go without reading the row first and give what the find-then-write path
    /// would: `dialect` takes it, the update would not read the stored row ([`update_reads_row`], or a data feed that
    /// wants the old values), no transaction cache or simulation holds the write, and authorization needs no read to
    /// decide it ([`Self::authorized_unread`]). `json` is whether the write gives a json field. See
    /// [`Self::update_if_exists`] and [`Self::upsert_fits`].
    fn writes_unread(
        &self,
        entity_name: &str,
        dialect: impl FnOnce(&moqui_db::dialect::Dialect) -> bool,
        write: UnreadWrite,
        json: bool,
    ) -> Result<bool, Error> {
        let (eligible, skip) = self.with_entity(entity_name, |entity, entity_dialect, _| {
            Ok((
                dialect(entity_dialect) && !entity.is_view && !update_reads_row(entity, json),
                entity.authorize_skip.trim().to_string(),
            ))
        })?;
        Ok(eligible
            && self.authorized_unread(entity_name, &skip, write)
            && !self.sim_active()
            && !self.transactions_for(entity_name)?.transaction_cache_active()
            && !load_feed::feed_wants_old(self, entity_name))
    }

    /// The authorization part of [`Self::writes_unread`]: no context is entered or authorization is disabled; or the user
    /// may both create and update the entity, so whichever the statement does was allowed (Parity-Diffs, atomic
    /// create-or-update), with no entity filter that a write of it is held to, which needs the stored row. An
    /// [`UnreadWrite::Update`] goes unread by that only where the entity's `authorize-skip` is `true`. A check that
    /// refuses or fails leaves the write to the find-then-write path, whose own check reports it.
    fn authorized_unread(&self, entity_name: &str, skip: &str, write: UnreadWrite) -> bool {
        let hooks = crate::hooks::get();
        if !crate::hooks::entered() || (hooks.authz_disabled)() {
            return true;
        }
        if skip != "true" && matches!(write, UnreadWrite::Update) {
            return false;
        }
        ["create", "update"].into_iter().all(|action| {
            match (hooks.entity_permitted)(entity_name, action, !skips_authz(skip, action)) {
                Some(Ok(permitted)) => permitted,
                Some(Err(err)) => {
                    tracing::debug!(error = %err, entity_name, action, "authorization check for an upsert failed");
                    false
                }
                None => false,
            }
        })
    }

    /// Whether `fields`, a record with its whole primary key, may be stored as one upsert ([`Self::upsert_record`]),
    /// as a data load stores it and as [`Self::create_or_update_value`] does: a statement that does not wait for an
    /// UPDATE or a read to say whether the row is there. It may when [`Self::writes_unread`] and no ECA rule matches a
    /// create or an update, so no rule depends on which one it was, and when the record sets no `statusId` outside the
    /// primary key (the entity-auto store checks a status change against the stored row). The row's other fields are
    /// left as they are, as a store leaves them. Not on MySQL for an entity with a unique index: `ON DUPLICATE KEY
    /// UPDATE` takes a conflict on any unique index, so a new key with another row's unique value would update that
    /// row.
    pub(crate) fn upsert_fits<K: std::borrow::Borrow<str> + Ord>(
        &self,
        entity_name: &str,
        fields: &BTreeMap<K, Value>,
    ) -> Result<bool, Error> {
        let json = self.with_entity(entity_name, |entity, _, _| {
            Ok(entity
                .fields
                .iter()
                .any(|field| field.is_json() && fields.get(field.name.as_str()).is_some_and(gives_keys)))
        })?;
        if !self.writes_unread(entity_name, moqui_db::sql::supports_upsert, UnreadWrite::Upsert, json)? {
            return Ok(false);
        }
        let (pk_complete, status, other_unique) = self.with_entity(entity_name, |entity, dialect, _| {
            let pk_complete = entity
                .pk_field_names()
                .iter()
                .all(|name| fields.get(*name).is_some_and(|value| !value.is_null()));
            // A `statusId` in the primary key names the row, so it cannot change.
            let status = entity.field("statusId").is_some_and(|field| !field.is_pk);
            let other_unique = moqui_db::sql::is_mysql(dialect) && entity.indexes.iter().any(|index| index.unique);
            Ok((pk_complete, status, other_unique))
        })?;
        if !pk_complete || other_unique || (status && fields.contains_key("statusId")) {
            return Ok(false);
        }
        Ok(load_feed::match_rules_with(self, entity_name, "create").is_empty()
            && load_feed::match_rules_with(self, entity_name, "update").is_empty())
    }

    /// The write [`Self::create_or_update_value`] makes in one statement where [`Self::upsert_fits`], for a value not
    /// read from the database: [`UnreadUpsert::Upsert`] when it sets a field other than the key and the stamp,
    /// [`UnreadUpsert::IfMissing`] when it sets only the key (an update of a row that is there would write nothing) and
    /// the insert's count comes back, or `None` for the find-then-write path. Also `None` when the value sets
    /// `lastUpdatedStamp`: on a conflict the upsert would write that stamp, where an update writes the transaction's.
    fn unread_upsert(&self, entity_name: &str, fields: &FieldMap) -> Result<Option<UnreadUpsert>, Error> {
        if fields.get(STAMP).is_some_and(|stamp| !stamp.is_null()) || !self.upsert_fits(entity_name, fields)? {
            return Ok(None);
        }
        let sets_field = self.with_entity(entity_name, |entity, _, _| {
            Ok(present_columns(entity, fields, true, true)
                .into_iter()
                .any(|column| column != STAMP && !entity.field(column).is_some_and(|f| f.is_creation_stamp())))
        })?;
        if sets_field {
            return Ok(Some(UnreadUpsert::Upsert));
        }
        // A data load that sends its writes without waiting gets no count back from the insert.
        Ok((!pipelining(&self.transactions_for(entity_name)?)).then_some(UnreadUpsert::IfMissing))
    }

    /// Insert, or update on a primary-key conflict, in one statement. Values are sealed the same way as a create.
    pub(crate) fn upsert_record(&self, entity_name: &str, fields: FieldMap) -> Result<(), Error> {
        let plain = self.normalize_values(entity_name, fields, false)?;
        self.require_pk(entity_name, &plain)?;
        let mut stack = HashSet::new();
        fk::enforce(self, entity_name, &plain, &mut stack)?;
        self.reject_view(entity_name, "create")?;
        self.finish_write(entity_name, "upsert", plain, None, None, None, None, None)
            .map(|_| ())
    }

    /// Run the write, or leave it with the cache when the gate handles it. Values are plaintext. `rules` are the
    /// ECA rules a caller already matched for this write; `None` matches them here. `stored` is the row an update read
    /// first; an update returns 0 without writing when [`Self::update_columns`] finds nothing to write. `modified` is
    /// the fields an update of a value read from the database changed (see [`Self::write_update`]); a field a run-before
    /// rule sets is added to it. `given` is the fields of an update's caller, for its ECA rules (see
    /// [`Self::write_update`]); `None` when the caller set each field of `plain`. `before` is what each field set since the
    /// value was read held then, for the pages that list the row (`watch/written.rs`). The ECA rules, the cache and the data
    /// feed get every field of `plain`; an update writes (and audits, and holds in a transaction cache) only its columns.
    #[allow(clippy::too_many_arguments)]
    fn finish_write(
        &self,
        entity_name: &str,
        operation: &str,
        plain: FieldMap,
        rules: Option<Vec<std::sync::Arc<EcaRule>>>,
        stored: Option<FieldMap>,
        modified: Option<&BTreeSet<Arc<str>>>,
        given: Option<&BTreeSet<Arc<str>>>,
        before: Option<&Before>,
    ) -> Result<Written, Error> {
        let grant = grant_period::grant(entity_name).filter(|_| !operation.starts_with("delete"));
        if grant.is_some() {
            // A standalone entity write needs the same serialization as one inside a service transaction.
            let tx = self.transactions_for(entity_name)?;
            if !tx.in_transaction() {
                return tx.run(crate::transaction::TransactionAttribute::UseOrBegin, None, || {
                    self.finish_write(entity_name, operation, plain, rules, stored, modified, given, before)
                });
            }
        }
        // `update-probe` is an update that leaves no trace when it matches no row; see `update_if_exists`. It is
        // authorized as an update. Its hit is an `update` when it updated a row, and the Rust-only `update-probe`
        // when it matched none.
        let probe = operation == "update-probe";
        // `create-if-missing` is a create that writes nothing when the row is there; see `create_if_missing`. Its hit
        // is a `create`, and the Rust-only `create-conflict` when the row was there.
        let if_missing = operation == "create-if-missing";
        // `delete-by-key` is a delete by a value that was not read from the database; see `delete_value_counted`.
        let by_key = operation == "delete-by-key";
        let operation = if by_key {
            "delete"
        } else if probe {
            "update"
        } else if if_missing {
            "create"
        } else {
            operation
        };
        // Declared first, so it drops last: the authorization cache is invalidated after the write.
        let _note = WriteNote(self, entity_name);
        let sub_type = if probe {
            RustOnlyEntityHits::UPDATE_PROBE
        } else if operation == "upsert" {
            RustOnlyEntityHits::UPSERT
        } else {
            operation
        };
        let changes = match &stored {
            Some(row) if operation == "update" && (crate::hooks::get().judges_update)(entity_name) => {
                field_changes(row, &plain, modified)
            }
            _ => Vec::new(),
        };
        let _artifact = EntityArtifact::push_changes(self, entity_name, operation, sub_type, &changes)?;
        let tx = self.transactions_for(entity_name)?;
        if tx.lock_track_enabled() {
            if let Ok(keys) = self.with_entity(entity_name, |entity, _, _| pk_values(entity, &plain)) {
                let pk = keys
                    .iter()
                    .map(|(name, value)| format!("{name}={}", moqui_lib::object::to_plain_string(value)))
                    .collect::<Vec<_>>()
                    .join(",");
                tx.note_entity_lock(entity_name, &pk);
            }
        }
        // An upsert matches ECA rules as a create, whether or not the row existed. Phase 6 `store`
        // needs a read first to pick create or update.
        let seal_operation = if operation == "upsert" { "create" } else { operation };
        // Update already matched in `write_update`.
        let rules = match rules {
            Some(rules) => rules,
            None => load_feed::match_rules_with(self, entity_name, seal_operation),
        };
        let eca = crate::hooks::entered();
        // The rules of each phase, so a write with none copies no values for them.
        let eca_before = eca && rules.iter().any(|rule| rule.run_before);
        let eca_after = eca && rules.iter().any(|rule| !rule.run_before);
        let mut plain = plain;
        let mut stored = stored;
        let mut modified = modified.cloned();
        if eca_before {
            let before = plain.clone();
            (crate::hooks::get().run_eca)(self, entity_name, seal_operation, true, &rules, &mut plain, None, given)?;
            // A run-before rule may have set fields (`entityValue` or `set-results`): convert them as a write would.
            if plain != before {
                let row_needed = self.with_entity(entity_name, |entity, _, _| {
                    rule_documents(entity, &before, &mut plain).map(|changed| changed && stored.is_none())
                })?;
                if row_needed && operation == "update" {
                    let keys = self.pk_map(entity_name, &plain)?;
                    let _raw = super::field_rw::RawReadGuard::enter();
                    let row = self
                        .refresh_by_pk(entity_name, &keys)?
                        .ok_or_else(|| Error::new(self.missing_update(entity_name, &plain)))?
                        .into_fields();
                    for (name, document) in &mut plain {
                        if matches!(document, Value::Map(_)) {
                            let patch = given_patch(before.get(name), document);
                            *document = json_field::merge_patches(row.get(name), &patch);
                        }
                    }
                    stored = Some(row);
                }
                plain = if operation == "delete" {
                    self.delete_fields(entity_name, plain)?
                } else {
                    self.normalize_values(entity_name, plain, operation == "update")?
                };
                // What it set is written, as Java's rule sets it on the value; the stamp stays the update's to set.
                if let Some(modified) = modified.as_mut() {
                    for (name, value) in &plain {
                        if &**name != STAMP && before.get(name).is_none_or(|was| !same_field_value(was, value)) {
                            modified.insert(name.clone());
                        }
                    }
                }
            }
        }
        let (write_columns, expected_stamp) = if operation == "update" {
            match self.update_columns(entity_name, stored.as_ref(), &mut plain, modified.as_ref())? {
                Some(columns) => (Some(columns.names), columns.expected_stamp),
                None => return Ok(Written::NOTHING),
            }
        } else {
            (None, None)
        };
        if let Some(grant) = grant {
            grant.check(self, entity_name, &plain, stored.as_ref())?;
        }
        // What an update writes of a json field is the keys it changes; the caches, the rules and the feed get the
        // document as the update leaves it.
        let patches = match &write_columns {
            Some(columns) => self.with_entity(entity_name, |entity, _, _| {
                Ok(written_patches(entity, columns, stored.as_ref(), &mut plain))
            })?,
            None => FieldMap::new(),
        };
        let filter = self.check_write_filter(
            entity_name,
            operation,
            &plain,
            stored.as_ref(),
            write_columns.as_deref(),
            by_key,
        )?;
        // The cache, the transaction frame and the data feed share these, and a write with no column filter or
        // encrypted field binds from them too.
        let cache_values = Arc::new(plain);
        // As Java binds only the fields an update changes, only those and the key are sealed and written: a stored field
        // that could not be decrypted is not written back, and one another transaction changed since the value was read
        // is left as it wrote it.
        let plain: Cow<'_, FieldMap> = match &write_columns {
            Some(columns) => Cow::Owned(self.with_entity(entity_name, |entity, _, _| {
                Ok(cache_values
                    .iter()
                    .filter(|(name, _)| {
                        columns.iter().any(|column| column == &***name)
                            || entity.field(name).is_some_and(|field| field.is_pk)
                    })
                    .map(|(name, value)| (name.clone(), patches.get(name).unwrap_or(value).clone()))
                    .collect::<BTreeMap<_, _>>())
            })?),
            None => Cow::Borrowed(&*cache_values),
        };
        let mut affected = 1;
        // What the run-after rules and the data feed need of the row as it was is read before the write: a held write
        // (plans/archive/TX-Cache.md G2, G3) hides it from a read after.
        let mut after_values = eca_after.then(|| (*cache_values).clone());
        // An after rule with `get-original-value` on an update or delete gets the row as it was before the write.
        let pre_row = if eca
            && (operation == "update" || operation == "delete")
            && rules.iter().any(|rule| !rule.run_before && rule.get_original_value)
        {
            let keys = self.pk_map(entity_name, &plain)?;
            self.find_by_pk(entity_name, &keys)?
        } else {
            None
        };
        // As for the stored row an update reads (see `write_update`): the row as this update leaves it.
        if let (Some(values), Some(row), Some(modified)) = (after_values.as_mut(), &pre_row, &modified) {
            if operation == "update" {
                take_unmodified(values, row.fields(), modified);
            }
        }
        // The data feed feeds an update only when a document field changes, so it needs the row as it was.
        let feed_old = if operation == "update" && !probe && load_feed::feed_wants_old(self, entity_name) {
            match (&stored, &pre_row) {
                (Some(row), _) => Some(row.clone()),
                (None, Some(row)) => Some(row.fields().clone()),
                (None, None) => {
                    let keys = self.pk_map(entity_name, &plain)?;
                    let _raw = super::field_rw::RawReadGuard::enter();
                    self.find_by_pk(entity_name, &keys)?.map(|row| row.fields().clone())
                }
            }
        } else {
            None
        };
        // A run-after rule on a delete sees the row as it was: read it now, before the row is gone.
        if let Some(values) = after_values.as_mut().filter(|_| operation == "delete") {
            if rules.iter().any(|rule| !rule.run_before && rule.get_entire_entity) {
                if let Some(row) = self
                    .refresh_fields(entity_name, values)
                    .ok()
                    .filter(|row| !row.is_empty())
                {
                    for (name, value) in row {
                        values.entry(name).or_insert(value);
                    }
                }
            }
        }
        let gate = cache::gate_write(
            self,
            entity_name,
            operation,
            &plain,
            probe || if_missing,
            stored.as_ref(),
        )?;
        if gate == WriteGate::Missed {
            return Ok(Written::NOTHING);
        }
        if gate == WriteGate::Proceed {
            // Java's `checkTableRuntime` before each write, when the group adds missing tables at runtime.
            self.check_table_runtime(entity_name);
            // A conditional write must match before it can leave an audit trail.
            let prepared = if if_missing || expected_stamp.is_some() {
                let facade = self.clone();
                self.with_entity(entity_name, |entity, _, _| {
                    field_rw::seal_unaudited(&facade, entity, plain)
                })?
            } else {
                self.seal_values(entity_name, seal_operation, plain, stored.as_ref())?
            };
            let (sql, params, row_key, mysql) = self.with_group(entity_name, |entity, dialect, _, _| {
                // A null an update or upsert names is written, so the field is cleared.
                let columns = present_columns(
                    entity,
                    &prepared,
                    operation == "update" || operation == "upsert",
                    operation == "update",
                );
                let mut key = String::new();
                key.push_str(&entity.full_name);
                key.push('|');
                key.push_str(&dialect.name);
                key.push('|');
                key.push_str(if if_missing { "create-if-missing" } else { operation });
                match &expected_stamp {
                    // `= NULL` is written `IS NULL`, which binds no value.
                    Some(Value::Null) => key.push_str("-guarded-null"),
                    Some(_) => key.push_str("-guarded"),
                    None => {}
                }
                key.push('|');
                for column in &columns {
                    key.push_str(column);
                    key.push(',');
                }
                // Where-clause values follow primary-key name order, which is the order `pk_condition` writes them.
                let params = if operation == "delete" {
                    pk_params(entity, &prepared)?
                } else if operation == "update" {
                    let mut params = bind_columns(&columns, &prepared);
                    params.extend(pk_params(entity, &prepared)?);
                    params.extend(expected_stamp.iter().filter(|stamp| !stamp.is_null()).cloned());
                    params
                } else {
                    bind_columns(&columns, &prepared)
                };
                let sql = super::sql_cache::cached(self, &key, || {
                    if operation == "delete" {
                        let condition = pk_condition(entity, &prepared)?;
                        Ok(delete(entity, dialect, Some(&condition))?.sql)
                    } else if operation == "update" {
                        let condition = pk_condition(entity, &prepared)?;
                        let condition = match &expected_stamp {
                            Some(stamp) => Condition::and(vec![condition, Condition::equals(STAMP, stamp.clone())]),
                            None => condition,
                        };
                        Ok(update(entity, dialect, &columns, Some(&condition))?.sql)
                    } else if operation == "upsert" {
                        insert_or_update(entity, dialect, &columns)
                    } else if if_missing {
                        insert_if_missing(entity, dialect, &columns)
                    } else {
                        insert(entity, dialect, &columns)
                    }
                })?;
                let row_key = if matches!(operation, "create" | "upsert") {
                    pk_key(entity, &prepared)
                } else {
                    0
                };
                Ok((sql, params, row_key, moqui_db::sql::is_mysql(dialect)))
            })?;
            // A data load sends its writes without waiting; an update that then finds no row fails the file later. Its
            // creates and upserts may go out several rows to a statement. A MySQL update runs now, as it can count no
            // row for one that is there ([`Self::unchanged_on_mysql`]).
            let deferred = expected_stamp.is_none()
                && !probe
                && !if_missing
                && operation != "delete"
                && !(mysql && operation == "update");
            let held = match &filter {
                Some(filter) => {
                    let guard = expected_stamp.as_ref();
                    self.execute_held(&tx, (entity_name, operation), &prepared, &cache_values, guard, filter)?
                }
                None => None,
            };
            affected = if let Some(rows) = held {
                if rows == 0 && by_key && filter.as_ref().is_some_and(write_filter::WriteFilter::refuses) {
                    return Err(Error::new(self.missing_value(operation, entity_name, &cache_values)));
                }
                rows
            } else if deferred && pipelining(&tx) {
                if operation == "update" {
                    let zero_rows = Some(self.missing_update(entity_name, &cache_values));
                    execute_deferred_tx(&tx, &sql, params, zero_rows)?;
                } else {
                    execute_deferred_row_tx(&tx, &sql, params, row_key)?;
                }
                1
            } else {
                execute_own_tx(&tx, &sql, &params)?
            };
            if probe {
                if affected == 0 {
                    return Ok(Written::NOTHING);
                }
                (crate::hooks::get().set_hit_detail)("update");
            } else if operation == "update" && affected == 0 {
                if expected_stamp.is_some() {
                    return Err(stale_version(entity_name));
                }
                if !(mysql && self.unchanged_on_mysql(entity_name, &cache_values)?) {
                    return Err(Error::new(self.missing_update(entity_name, &cache_values)));
                }
                affected = 1;
            } else if if_missing && affected == 0 {
                (crate::hooks::get().set_hit_detail)(RustOnlyEntityHits::CREATE_CONFLICT);
                return Ok(Written::NOTHING);
            }
        }
        // The row is written: said before anything that may read it, write it again or fail. So a run-after rule finds
        // it in the cache, and a rule that fails leaves no cached find without a row that stays (its failure is caught and the
        // transaction goes on), or with one the rollback takes away. As Java's `EntityCache`, a cache clear or cluster
        // publish that fails is logged.
        let write = RowWrite {
            operation,
            fields: write_columns.as_deref(),
            was: Was {
                stored: stored.as_ref(),
                before: before.map(|before| &**before),
                unread: before.is_none(),
                // the row, or the value the caller read before, in this transaction and not a while ago
                sure: tx
                    .frame_token()
                    .is_some_and(|frame| stored.is_some() || before.is_some_and(|before| before.frame == Some(frame))),
            },
        };
        if let Err(err) = cache::on_write_shared(self, entity_name, &cache_values, &write) {
            tracing::error!(error = %err, "Could not clear or publish the cache for {operation} of {entity_name}");
        }
        load_feed::note_touch(self, entity_name, seal_operation, Some(&cache_values), feed_old);
        after_statement(self, &tx, true);
        // The audit of a conditional write, which had to match first.
        if gate == WriteGate::Proceed && expected_stamp.is_some() && !probe {
            let mut audited = Cow::Borrowed(&*cache_values);
            if !patches.is_empty() {
                audited.to_mut().extend(patches);
            }
            self.with_entity(entity_name, |entity, _, _| {
                field_rw::audit_write(self, entity, "update", &audited, stored.as_ref())
            })?;
        } else if gate == WriteGate::Proceed && if_missing {
            self.with_entity(entity_name, |entity, _, _| {
                field_rw::audit_write(self, entity, "create", &cache_values, None)
            })?;
        }
        if let Some(mut values) = after_values {
            (crate::hooks::get().run_eca)(
                self,
                entity_name,
                seal_operation,
                false,
                &rules,
                &mut values,
                pre_row.as_ref(),
                given,
            )?;
        }
        // What a create or an update wrote of the stamp, for the value written ([`ReadState::synced`]).
        let stamp = (operation != "delete")
            .then(|| cache_values.get(STAMP).cloned())
            .flatten();
        Ok(Written { rows: affected, stamp })
    }

    /// An update on MySQL that counted no row, when the row is there: MySQL counts the rows an update changes, not the
    /// ones it matches (the driver does not set `CLIENT_FOUND_ROWS`, as the insert of `insert_if_missing` counts a row
    /// only when it inserts), so an update that leaves the row as it was counts none: an amount past the column's scale
    /// that rounds to the one stored, or the same stamp in the transaction that wrote the row. Java's driver counts
    /// the rows matched. The row is read by its key without authorization, as the update was authorized already.
    fn unchanged_on_mysql(&self, entity_name: &str, values: &FieldMap) -> Result<bool, Error> {
        let _hits = RustOnlyEntityHits::enter(RustOnlyEntityHits::UPDATE_UNCHANGED);
        let _raw = super::field_rw::RawReadGuard::enter();
        let mut find = self.find(entity_name)?.use_cache(false).disable_authz();
        for (field, value) in self.pk_map(entity_name, values)? {
            find = find.eq(&field, value);
        }
        Ok(find.one_internal("refresh")?.is_some())
    }

    /// As Java's `updateExtended`: an update of a row that is not there is an error, not a silent no-op.
    pub fn missing_update(&self, entity_name: &str, values: &FieldMap) -> String {
        self.missing_value("update", entity_name, values)
    }

    /// The error of a write (`update` or `delete`) of a row that is not there, or that the user's entity filters say is
    /// not there for the user.
    pub(crate) fn missing_value(&self, operation: &str, entity_name: &str, values: &FieldMap) -> String {
        let keys = self
            .with_entity(entity_name, |entity, _, _| pk_values(entity, values))
            .unwrap_or_default()
            .iter()
            .map(|(name, value)| format!("{name}={}", moqui_lib::object::to_plain_string(value)))
            .collect::<Vec<_>>()
            .join(", ");
        format!("Tried to {operation} a value that does not exist [{entity_name}: {keys}]")
    }

    pub(crate) fn refresh_fields(&self, entity_name: &str, values: &FieldMap) -> Result<FieldMap, Error> {
        self.refresh_value(entity_name, values).map(EntityValue::into_fields)
    }

    /// The row of the key in `values`, read again past the shared entity cache, as a find reads it.
    pub(crate) fn refresh_value(&self, entity_name: &str, values: &FieldMap) -> Result<EntityValue, Error> {
        let keys = self.pk_map(entity_name, values)?;
        self.refresh_by_pk(entity_name, &keys)?
            .ok_or_else(|| Error::new(format!("refresh found no {entity_name}")))
    }

    fn refresh_by_pk(&self, entity_name: &str, keys: &FieldMap) -> Result<Option<EntityValue>, Error> {
        // The key converted to the fields' types, as a write binds it: a date-time given as epoch milliseconds
        // (`fromDate: 0`) is a timestamp to the database, not a number, and an id given as a number is text. MySQL 8
        // compares as numbers in each later run of a statement a number was bound to for a text column, where every id
        // that is not one is 0.
        let keys = self.normalize_values(entity_name, keys.clone(), true)?;
        // Refresh bypasses the shared entity cache but still sees transaction-held rows.
        let mut find = self.find(entity_name)?.use_cache(false);
        for (field, value) in keys {
            find = find.eq(&field, value);
        }
        find.one_internal("refresh")
    }

    pub fn find_by_pk(&self, entity_name: &str, keys: &FieldMap) -> Result<Option<EntityValue>, Error> {
        let mut find = self.find(entity_name)?;
        for (field, value) in keys {
            find = find.eq(field, value.clone());
        }
        find.one()
    }

    pub fn pk_map(&self, entity_name: &str, values: &FieldMap) -> Result<FieldMap, Error> {
        self.with_entity(entity_name, |entity, _, _| pk_values(entity, values))
    }

    fn require_pk(&self, entity_name: &str, values: &FieldMap) -> Result<(), Error> {
        self.pk_map(entity_name, values).map(|_| ())
    }

    pub(crate) fn next_secondary_id(&self, entity_name: &str, values: &FieldMap) -> Result<(String, String), Error> {
        self.secondary_ids(entity_name, values)
            .map(|(field, next, _)| (field, next))
    }

    /// [`Self::next_secondary_id`], with the sequence values the siblings have now as text.
    pub(crate) fn secondary_ids(
        &self,
        entity_name: &str,
        values: &FieldMap,
    ) -> Result<(String, String, Vec<String>), Error> {
        let (seq_field, pad, keys) = self.with_entity(entity_name, |entity, _, _| {
            let pks = entity.pk_field_names();
            let Some((seq_field, primary)) = pks.split_last().filter(|(_, primary)| !primary.is_empty()) else {
                return Err(Error::new(format!(
                    "cannot call set_sequenced_id_secondary on {}, it needs at least 2 primary key fields",
                    entity.full_name
                )));
            };
            let seq_field = seq_field.to_string();
            let mut keys = Vec::new();
            for pk in primary {
                let value = values
                    .get(*pk)
                    .filter(|value| !value.is_null())
                    .cloned()
                    .ok_or_else(|| Error::new(format!("primary key {pk} is required on {}", entity.full_name)))?;
                keys.push(((*pk).to_string(), value));
            }
            Ok((seq_field, entity.sequence_secondary_padded_length, keys))
        })?;
        // Only the sequence field: a sibling's other fields are not needed, and an entity numbered this way (a page's
        // versions) has more rows with every write (plans/archive/Profiling.md, Round 15). In a transaction-cache frame the
        // find still sees the held rows.
        let mut find = self.find(entity_name)?.select_field(&seq_field);
        for (field, value) in keys {
            find = find.eq(&field, value);
        }
        let rows = find.list()?;
        let mut highest: i64 = 0;
        let mut found = false;
        let mut existing = Vec::with_capacity(rows.len());
        for row in rows.iter() {
            let Some(value) = row.get(&seq_field) else {
                continue;
            };
            existing.push(to_plain_string(value));
            if let Value::I64(number) = basic_convert(value, "Long").value {
                found = true;
                highest = highest.max(number);
            }
        }
        let next = if found { highest.saturating_add(1) } else { 1 };
        let width = usize::try_from(pad).unwrap_or(2);
        Ok((seq_field, format!("{next:0width$}"), existing))
    }

    /// The fields of `values` that a create would store as something other than `stored` holds: each converted to its
    /// field's type as the insert binds it, with nothing filled in, and compared as an update compares (both null, or
    /// the same value, a number by value). For a write that may have run already, as an interrupted import's replay.
    pub fn fields_unlike_stored(
        &self,
        entity_name: &str,
        values: &FieldMap,
        stored: &EntityValue,
    ) -> Result<Vec<Arc<str>>, Error> {
        let converted = self.with_entity(entity_name, |entity, _, _| {
            convert_fields(entity, values.clone(), None::<fn() -> Value>)
        })?;
        let same = |old: &Value, new: &Value| match (old, new) {
            // by value: a column of fixed scale gives back `12.500000` for `12.5`
            (Value::Decimal(old), Value::Decimal(new)) => old.cmp(new) == std::cmp::Ordering::Equal,
            _ => same_field_value(old, new),
        };
        Ok(converted
            .into_iter()
            .filter(|(name, value)| !same(stored.get(name).unwrap_or(&Value::Null), value))
            .map(|(name, _)| name)
            .collect())
    }

    /// Each field converted to its type. A create sets a missing `lastUpdatedStamp`; an update (`update`) leaves the
    /// stamp to [`Self::update_columns`].
    pub(crate) fn normalize_values(
        &self,
        entity_name: &str,
        values: FieldMap,
        update: bool,
    ) -> Result<FieldMap, Error> {
        self.with_entity(entity_name, |entity, _, _| {
            let mut fields = convert_fields(entity, values, (!update).then_some(|| self.write_stamp(entity_name)))?;
            if update {
                // the map first: an update seldom names them, and the field lookup is a scan
                for name in ["createdDate", "createdByUserId"] {
                    if fields.contains_key(name) && entity.field(name).is_some_and(|f| f.is_creation_stamp()) {
                        fields.remove(name);
                    }
                }
            }
            Ok(fields)
        })
    }

    /// `stored` is the row an update read first, which its audit log compares with.
    fn seal_values<'a>(
        &self,
        entity_name: &str,
        operation: &str,
        values: Cow<'a, FieldMap>,
        stored: Option<&FieldMap>,
    ) -> Result<Cow<'a, FieldMap>, Error> {
        let facade = self.clone();
        self.with_entity(entity_name, |entity, _, _| {
            field_rw::before_write_shared(&facade, entity, operation, values, stored)
        })
    }

    /// Java's `lastUpdatedStamp`: when the transaction in place began, so every row one transaction writes has the
    /// same stamp, else the wall clock.
    fn write_stamp(&self, entity_name: &str) -> Value {
        let began = self
            .transactions_for(entity_name)
            .ok()
            .and_then(|tx| tx.start_time_millis())
            .filter(|millis| *millis > 0);
        let millis = began.unwrap_or_else(|| {
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()
                .and_then(|duration| i64::try_from(duration.as_millis()).ok())
                .unwrap_or(0)
        });
        basic_convert(&Value::I64(millis), "Timestamp").value
    }

    fn reject_view(&self, entity_name: &str, verb: &str) -> Result<(), Error> {
        self.with_entity(entity_name, |entity, _, _| {
            if entity.is_view {
                Err(Error::new(format!("cannot {verb} view-entity {}", entity.full_name)))
            } else {
                Ok(())
            }
        })
    }
}

fn pk_values(entity: &EntityDefinition, values: &FieldMap) -> Result<FieldMap, Error> {
    let mut keys = BTreeMap::new();
    for pk in entity.pk_field_names() {
        let (name, value) = values
            .get_key_value(pk)
            .filter(|(_, value)| !value.is_null())
            .ok_or_else(|| Error::new(format!("primary key {pk} is required on {}", entity.full_name)))?;
        keys.insert(Arc::clone(name), value.clone());
    }
    if keys.is_empty() {
        return Err(Error::new(format!("{} has no primary key", entity.full_name)));
    }
    Ok(keys)
}

/// Primary-key values in the order [`pk_condition`] binds them.
/// A hash of the primary key of `values`, which names the row to [`crate::driver::DbConnection::execute_deferred_row`].
/// Two keys that hash the same only send their rows in two statements.
fn pk_key(entity: &EntityDefinition, values: &FieldMap) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    // A write is never to a view, so the key is the entity's own primary key fields.
    for field in entity.fields.iter().filter(|field| field.is_pk) {
        match values.get(field.name.as_str()) {
            Some(Value::String(text)) => text.hash(&mut hasher),
            Some(Value::I64(number)) => number.hash(&mut hasher),
            Some(Value::I32(number)) => i64::from(*number).hash(&mut hasher),
            Some(Value::Null) | None => 0u8.hash(&mut hasher),
            Some(other) => moqui_lib::object::to_plain_string(other).hash(&mut hasher),
        }
    }
    hasher.finish()
}

/// The key's values as [`pk_condition`]'s statement binds them.
fn pk_params(entity: &EntityDefinition, values: &FieldMap) -> Result<Vec<Value>, Error> {
    Ok(pk_values(entity, values)?
        .into_iter()
        .map(|(field, value)| moqui_db::sql::typed_value(entity.java_type_of(&field), value))
        .collect())
}

fn pk_condition(entity: &EntityDefinition, values: &FieldMap) -> Result<Condition, Error> {
    let keys = pk_values(entity, values)?;
    let mut parts: Vec<Condition> = keys
        .into_iter()
        .map(|(field, value)| Condition::equals(&*field, value))
        .collect();
    if parts.len() == 1 {
        return Ok(parts.remove(0));
    }
    Ok(Condition::and(parts))
}

/// A condition for each statement of [`EntityFacade::delete_keys`] that names the rows of `keys`.
fn keys_conditions<K: std::borrow::Borrow<FieldMap>>(
    entity: &EntityDefinition,
    keys: &[K],
) -> Result<Vec<Condition>, Error> {
    let pk = entity.pk_field_names();
    keys.chunks(delete_rows_per_statement(pk.len()))
        .map(|part| {
            if let [name] = pk.as_slice() {
                let values = part
                    .iter()
                    .map(|key| key.borrow().get(*name).cloned().unwrap_or(Value::Null))
                    .collect();
                return Ok(Condition::is_in(*name, values));
            }
            let each = part
                .iter()
                .map(|key| pk_condition(entity, key.borrow()))
                .collect::<Result<_, _>>()?;
            Ok(Condition::or(each))
        })
        .collect()
}

fn present_columns<'a>(
    entity: &'a EntityDefinition,
    values: &FieldMap,
    include_null: bool,
    skip_pk: bool,
) -> Vec<&'a str> {
    entity
        .fields
        .iter()
        .filter(|field| {
            if skip_pk && field.is_pk {
                return false;
            }
            matches!(values.get(field.name.as_str()), Some(value) if include_null || !value.is_null())
        })
        .map(|field| field.name.as_str())
        .collect()
}

/// The values a statement binds for `columns`; a json field's document as its JSON text.
fn bind_columns(columns: &[&str], values: &FieldMap) -> Vec<Value> {
    columns
        .iter()
        .map(|column| values.get(*column).map_or(Value::Null, json_field::bind))
        .collect()
}

/// Sends the entity-changed notice ([`cache::note_changed`]) once the write is over, also when it ends early or fails.
struct WriteNote<'a>(&'a EntityFacade, &'a str);

impl Drop for WriteNote<'_> {
    fn drop(&mut self) {
        cache::note_changed(self.0, Some(self.1));
    }
}

thread_local! {
    static RUST_ONLY_SUB_TYPE: std::cell::Cell<Option<&'static str>> = const { std::cell::Cell::new(None) };
}

/// While held, entity operations on this thread are counted as artifact hits under `sub_type` instead of Java's find
/// method or write operation. For reads Java does not make: FK existence checks (Java leaves those to the database)
/// and the load report counts. They are still pushed, authorized and counted, but in bins of their own, so a
/// comparison with Java can set them apart. The previous sub type is restored on drop.
#[must_use = "the sub type is restored when the guard drops"]
pub struct RustOnlyEntityHits(Option<&'static str>);

impl RustOnlyEntityHits {
    /// FK existence reads before a write.
    pub const FK_CHECK: &'static str = "fk-check";
    /// The record counts the startup load reports.
    pub const LOAD_REPORT: &'static str = "load-report";
    /// The UPDATE create-or-update tries before it reads the row, when it matched no row (Java reads first).
    pub const UPDATE_PROBE: &'static str = "update-probe";
    /// The insert create-or-update makes for a row it found missing, when another transaction had created it since.
    pub const CREATE_CONFLICT: &'static str = "create-conflict";
    /// The one statement that creates or updates a row, of a data load or a create-or-update where it fits (Java finds
    /// the row, then creates or updates it).
    pub const UPSERT: &'static str = "upsert";
    /// The read by key after a MySQL update counted no row, which finds the row there when the update left it as it
    /// was (Java's driver counts the rows matched).
    pub const UPDATE_UNCHANGED: &'static str = "update-unchanged";
    /// The read by key of the row a write is held to the user's entity filters with, when the write read none.
    pub const WRITE_FILTER: &'static str = "write-filter";

    pub fn enter(sub_type: &'static str) -> Self {
        Self(RUST_ONLY_SUB_TYPE.with(|current| current.replace(Some(sub_type))))
    }
}

impl Drop for RustOnlyEntityHits {
    fn drop(&mut self) {
        RUST_ONLY_SUB_TYPE.with(|current| current.set(self.0));
    }
}

fn rust_only_sub_type() -> Option<&'static str> {
    RUST_ONLY_SUB_TYPE.with(std::cell::Cell::get)
}

/// An `AT_ENTITY` frame on the artifact stack for one entity operation.
///
/// The frame is decided against the one below it, so a service or screen that was allowed to do
/// this inherits the entity access. An entity whose `authorize-skip` covers the operation is
/// pushed without needing an allow.
pub(crate) struct EntityArtifact {
    pushed: bool,
}

impl EntityArtifact {
    /// `sub_type` is the hit sub-type, Java's find method or write operation: `list`, `count`, `create`.
    pub(crate) fn push(
        facade: &EntityFacade,
        entity_name: &str,
        operation: &str,
        sub_type: &str,
    ) -> Result<Self, Error> {
        Self::push_changes(facade, entity_name, operation, sub_type, &[])
    }

    /// [`Self::push`] of an update that makes `changes`.
    fn push_changes(
        facade: &EntityFacade,
        entity_name: &str,
        operation: &str,
        sub_type: &str,
        changes: &[crate::hooks::FieldChange<'_>],
    ) -> Result<Self, Error> {
        if !crate::hooks::entered() {
            return Ok(Self { pushed: false });
        }
        let action = if operation == "upsert" { "create" } else { operation };
        let skip = facade
            .with_entity(entity_name, |entity, _, _| Ok(entity.authorize_skip.clone()))
            .unwrap_or_default();
        let requires_authz = !skips_authz(&skip, action);
        let outcome = (crate::hooks::get().push_entity)(
            entity_name,
            action,
            requires_authz,
            rust_only_sub_type().unwrap_or(sub_type),
            changes,
        );
        match outcome {
            Some(Ok(())) => Ok(Self { pushed: true }),
            Some(Err(err)) => Err(Error::new(err.message().to_string()).with_source(err)),
            None => Ok(Self { pushed: false }),
        }
    }
}

/// `authorize-skip` is `true`, or a list that can name `create` and `view`. Update and delete
/// are skipped only by `true`.
fn skips_authz(skip: &str, action: &str) -> bool {
    match skip {
        "" | "false" => false,
        "true" => true,
        list => matches!(action, "create" | "view") && list.split(',').any(|part| part.trim() == action),
    }
}

impl Drop for EntityArtifact {
    fn drop(&mut self) {
        if !self.pushed {
            return;
        }
        (crate::hooks::get().pop_artifact)();
    }
}

const STAMP: &str = "lastUpdatedStamp";

/// An optimistic-lock update of a version another write changed since: a conflict with durable state (HTTP 409).
#[track_caller]
fn stale_version(entity_name: &str) -> Error {
    crate::error::Error::of_kind(
        crate::error::ErrorKind::Conflict,
        format!("{entity_name} was updated by someone else. Refresh before saving."),
    )
    .into()
}

/// What [`EntityFacade::finish_write`] wrote: the rows, and the `lastUpdatedStamp` of a create or an update that wrote
/// one.
struct Written {
    rows: u64,
    stamp: Option<Value>,
}

impl Written {
    const NOTHING: Self = Self { rows: 0, stamp: None };
}

/// Rows one statement of [`EntityFacade::delete_keys`] deletes at most: Oracle takes up to 1000 items in an IN list.
const DELETE_IN_ITEMS: usize = 1000;
/// Values one such statement binds at most, under SQL Server's 2100 parameters.
const DELETE_BINDS: usize = 2000;

/// The rows one statement of [`EntityFacade::delete_keys`] deletes for an entity with `pk_fields` primary key fields.
pub(crate) fn delete_rows_per_statement(pk_fields: usize) -> usize {
    (DELETE_BINDS / pk_fields.max(1)).clamp(1, DELETE_IN_ITEMS)
}

/// Which field defaults to fill, as the `pks` argument of Java's `checkSetFieldDefaults`.
#[derive(Clone, Copy)]
enum DefaultFields {
    All,
    Pk,
    NonPk,
}

/// A field's `default`, read once for the forms that need no script: a quoted string with nothing to expand, a number,
/// another field of the value, or `ec.user.nowTimestamp` or `ec.user.userId`, which also work with no context entered.
enum FieldDefault {
    Literal(Value),
    Field(String),
    NowTimestamp,
    UserId,
    PrimarySequence(String),
    Expression(String),
}

impl FieldDefault {
    fn parse(entity: &EntityDefinition, default: &str) -> Self {
        let quoted = ['\'', '"']
            .into_iter()
            .find_map(|quote| default.strip_prefix(quote)?.strip_suffix(quote));
        if let Some(inner) = quoted.filter(|inner| !inner.contains(['\'', '"', '\\', '$'])) {
            return Self::Literal(Value::string(inner));
        }
        if default.starts_with(|ch: char| ch.is_ascii_digit() || ch == '-') && default.parse::<f64>().is_ok() {
            return Self::Literal(Value::string(default));
        }
        match default {
            "ec.user.nowTimestamp" => Self::NowTimestamp,
            "ec.user.userId" => Self::UserId,
            // Native so raw entity creates can use the same default without an entered script context.
            seq if seq
                .strip_prefix("ec.entity.sequencedIdPrimary('")
                .and_then(|s| s.strip_suffix("')"))
                == Some(entity.full_name.as_str()) =>
            {
                Self::PrimarySequence(entity.full_name.clone())
            }
            name if entity.field(name).is_some() => Self::Field(name.to_string()),
            _ => Self::Expression(default.to_string()),
        }
    }
}

/// A default expression, run with the stored fields and then the value's fields in the context, as Java pushes the
/// `dbValueMap` and then the value map.
fn eval_field_default(expression: &str, values: &FieldMap, stored: Option<&FieldMap>) -> Result<Value, Error> {
    let _frame = crate::hooks::ScriptFrame::push();
    for (name, value) in stored.into_iter().flatten().chain(values) {
        crate::hooks::set_name(name, value.clone())?;
    }
    Ok(crate::hooks::eval(expression)?)
}

/// A `pq-expression` alias's value, as Java's `get` evaluates it with the row's stored fields in the context. A failing
/// expression is logged and reads as null, where Java throws: as for other independent pieces (AGENTS.md failure
/// tolerance), one bad expression does not fail the read of a row, its map, or a form-list of such rows.
fn eval_pq_alias(entity_name: &str, alias: &str, expression: &str, fields: &FieldMap) -> Value {
    let evaluated = (|| {
        let _frame = crate::hooks::ScriptFrame::push();
        for (name, value) in fields {
            crate::hooks::set_name(name, value.clone())?;
        }
        Ok::<_, Error>(crate::hooks::eval(expression)?)
    })();
    evaluated.unwrap_or_else(|err| {
        tracing::error!(
            error = %err,
            "Error evaluating pq-expression [{expression}] of alias {alias} on entity {entity_name}, reading null"
        );
        Value::Null
    })
}

fn has_field_defaults(entity: &EntityDefinition) -> bool {
    entity
        .fields
        .iter()
        .any(|field| field.default_value.as_deref().is_some_and(|d| !d.trim().is_empty()))
}

/// Whether an update reads the stored row first, as Java's `update` refreshes for `needsAuditLog`, `createOnlyAny`,
/// `optimisticLock` and `hasFieldDefaults`. Java's fifth reason, a data feed document on the entity, is
/// [`load_feed::feed_wants_old`]. `json` is whether the update gives a json field ([`gives_json`]): its document as the
/// update leaves it needs the row's. A json field only counts then, so one that is audited (`custom-fields`) costs an
/// update that does not give it no read.
fn update_reads_row(entity: &EntityDefinition, json: bool) -> bool {
    json || entity.create_only
        || entity.optimistic_lock
        || has_field_defaults(entity)
        || entity.fields.iter().filter(|field| !field.is_json()).any(|field| {
            field.create_only
                || field
                    .enable_audit_log
                    .as_deref()
                    .is_some_and(|flag| matches!(flag, "true" | "update"))
        })
}

/// What an update of the row `stored` with `plain` changes, but its stamp: of the fields in `modified` when it is given,
/// as [`EntityFacade::update_columns`] writes them.
fn field_changes<'a>(
    stored: &'a FieldMap,
    plain: &'a FieldMap,
    modified: Option<&BTreeSet<Arc<str>>>,
) -> Vec<crate::hooks::FieldChange<'a>> {
    plain
        .iter()
        .filter(|(name, _)| &***name != STAMP && modified.is_none_or(|modified| modified.contains(*name)))
        .map(|(name, value)| (&**name, stored.get(name).unwrap_or(&Value::Null), value))
        .filter(|(_, old, value)| !same_field_value(old, value))
        .collect()
}

/// The fields of `plain`, an update's values converted to their types, that changed from what a value read from the
/// database held (`before`, see [`EntityValue::read_before`]): each one set to something else, or set when it held
/// nothing. The stamp only when it read a non-null one, as Java counts `lastUpdatedStamp` against `dbValueMap`. The
/// primary key is the one read ([`EntityFacade::same_row`]).
fn modified_fields(entity: &EntityDefinition, before: &Before, plain: &FieldMap) -> BTreeSet<Arc<str>> {
    let mut names = BTreeSet::new();
    for (name, old) in before.iter() {
        let (Some(field), Some(value)) = (entity.field(name), plain.get(name)) else {
            continue;
        };
        if field.is_pk || old.as_ref().is_some_and(|old| !is_changed(old, value)) {
            continue;
        }
        if &**name == STAMP && old.as_ref().is_none_or(Value::is_null) {
            continue;
        }
        names.insert(name.clone());
    }
    names
}

/// Each field of `row`, a stored row just read, that `modified` does not name into `values`, the fields of an update of a
/// value read from the database: such a value holds a field it did not change as it read it, and another transaction
/// may have written it since. The stamp stays the value's, for the optimistic lock check.
fn take_unmodified(values: &mut FieldMap, row: &FieldMap, modified: &BTreeSet<Arc<str>>) {
    for (name, value) in row {
        if &**name != STAMP && !modified.contains(name) {
            values.insert(name.clone(), value.clone());
        }
    }
}

/// Whether a field was set to another value than `old`, what it held when it was read: of a json field, whether it gives a
/// key to change ([`given_patch`]).
fn is_changed(old: &Value, value: &Value) -> bool {
    match value {
        Value::Map(_) => gives_keys(&given_patch(Some(old), value)),
        _ => !same_field_value(old, value),
    }
}

/// Whether an update leaves a field as stored: both null, or the same value (a number by value, so `10.0` and
/// `10.000000` are the same). Two documents of a json field are the same when each key is, a null one as an absent one.
pub(crate) fn same_field_value(old: &Value, new: &Value) -> bool {
    if matches!(old, Value::Map(_)) || matches!(new, Value::Map(_)) {
        return json_field::merge(None, old) == json_field::merge(None, new);
    }
    match (old.is_null(), new.is_null()) {
        (true, true) => true,
        (false, false) => {
            old == new || moqui_lib::object::to_plain_string(old) == moqui_lib::object::to_plain_string(new)
        }
        _ => false,
    }
}
