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

//! Encrypt on write, decrypt on read, audit changed fields, and overlay localized fields.

use std::cell::Cell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::sync::Arc;

use moqui_db::json_field::key_name;
use moqui_db::model::{blind_index_name, is_blind_index_of, EntityDefinition, EntityModel, FieldDefinition, PqAlias};
use moqui_db::sql::{Condition, FieldRef};
use moqui_lib::error::Error;
use moqui_lib::object::{decimal_compare, to_plain_string, Value};

use super::crypto::{blind_index, blind_indexes, is_v2, open_v2, seal_v2, FieldAd, FieldKeys};
use super::facade::EntityFacade;
use super::value::FieldMap;

pub(super) const AUDIT_ENTITY: &str = "moqui.entity.EntityAuditLog";
/// The field of it that says which rows one transaction wrote ([`crate::transaction::TransactionManager::transaction_id`]).
pub(super) const AUDIT_TRANSACTION: &str = "changedInTransactionId";
const LOCALIZED_ENTITY: &str = "moqui.basic.LocalizedEntityField";
const LOCALIZED_MESSAGE: &str = "moqui.basic.LocalizedMessage";
const TEXT_LIMIT: usize = 4000;

thread_local! {
    static RAW_READ: Cell<bool> = const { Cell::new(false) };
}

/// Sets the raw-read flag and restores the value it replaced on drop, so a nested raw read leaves
/// the outer one in place.
pub(super) struct RawReadGuard(bool);

impl RawReadGuard {
    pub(super) fn enter() -> Self {
        Self(RAW_READ.with(|flag| flag.replace(true)))
    }
}

impl Drop for RawReadGuard {
    fn drop(&mut self) {
        RAW_READ.with(|flag| flag.set(self.0));
    }
}

pub(crate) fn raw_read() -> bool {
    RAW_READ.with(Cell::get)
}

/// Prepare field values before SQL. Encrypts, then the returned map is what the binder uses.
pub fn before_write(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    operation: &str,
    values: FieldMap,
) -> Result<FieldMap, Error> {
    before_write_known(facade, entity, operation, values, None)
}

/// [`before_write`] for an update that already read the stored row (`stored`), which the audit log compares with
/// instead of reading it again.
pub(crate) fn before_write_known(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    operation: &str,
    values: FieldMap,
    stored: Option<&FieldMap>,
) -> Result<FieldMap, Error> {
    audit_log(facade, entity, operation, &values, stored)?;
    encrypt_fields(facade, entity, values)
}

/// [`before_write_known`] for values a caller keeps: borrowed back when no field is encrypted, so a write of an entity
/// with no encrypted field does not copy them.
pub(crate) fn before_write_shared<'a>(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    operation: &str,
    values: std::borrow::Cow<'a, FieldMap>,
    stored: Option<&FieldMap>,
) -> Result<std::borrow::Cow<'a, FieldMap>, Error> {
    audit_log(facade, entity, operation, &values, stored)?;
    if !has_encrypted(entity) {
        return Ok(values);
    }
    encrypt_fields(facade, entity, values.into_owned()).map(std::borrow::Cow::Owned)
}

/// [`before_write_shared`] with no audit log. The caller audits a conditional write with [`audit_write`]
/// once it knows the statement wrote a row.
pub(crate) fn seal_unaudited<'a>(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    values: std::borrow::Cow<'a, FieldMap>,
) -> Result<std::borrow::Cow<'a, FieldMap>, Error> {
    if !has_encrypted(entity) {
        return Ok(values);
    }
    encrypt_fields(facade, entity, values.into_owned()).map(std::borrow::Cow::Owned)
}

/// The audit log of a write, as [`before_write_shared`] writes it; for [`seal_unaudited`].
pub(crate) fn audit_write(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    operation: &str,
    values: &FieldMap,
    stored: Option<&FieldMap>,
) -> Result<(), Error> {
    audit_log(facade, entity, operation, values, stored)
}

/// Take the encrypted fields whose stored value did not open out of `values`, a row to delete: a delete writes no field,
/// and the placeholder is refused as a value ([`encrypt_fields`]), which would keep the row for good.
pub(crate) fn drop_unopened(entity: &EntityDefinition, values: &mut FieldMap) {
    for field in entity.fields.iter().filter(|field| field.encrypt) {
        let unopened = values
            .get(field.name.as_str())
            .and_then(Value::as_str)
            .is_some_and(is_decrypt_failed);
        if unopened {
            values.remove(field.name.as_str());
        }
    }
}

/// Encrypt a row read from the database for a copy of it, with no audit: nothing about it changed.
pub(crate) fn seal_stored(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    values: FieldMap,
) -> Result<FieldMap, Error> {
    encrypt_fields(facade, entity, values)
}

/// Decrypt a row as read. The stored values stay as they are: localization is applied when a field is read, through
/// [`super::EntityValue::get_localized`], as Java's `getKnownField`, so a write of the value writes what was stored.
pub fn after_read(facade: &EntityFacade, entity: &EntityDefinition, values: FieldMap) -> Result<FieldMap, Error> {
    decrypt_fields(facade, entity, values)
}

/// A `v2` value a read left as it is stored: the name the row holds it by and the primary key its value is bound to,
/// taken when the row was read (plans/archive/Sealed-Secrets.md §3.2: a value keeps the entity and key it was read under).
#[derive(Debug, Clone)]
pub(crate) struct SealedRead {
    pub name: Arc<str>,
    pub pk: Arc<[String]>,
}

/// A row as a find reads it, with each `v2` value left as it is stored, to be opened when its field is read
/// ([`open_sealed`], plans/archive/Sealed-Secrets.md §3.5): so the entity cache holds ciphertext and a find that never reads an
/// encrypted field decrypts nothing. A value in a format of Moqui Java is decrypted here, as [`after_read`] does, when
/// `crypt-read-java` allows it.
pub(crate) fn seal_read(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    values: FieldMap,
) -> Result<(FieldMap, Vec<SealedRead>), Error> {
    open_read(facade, entity, values, true)
}

/// The text of `stored`, the `v2` value of `name` in a row of `entity_name` read under the primary key `pk`
/// ([`seal_read`]); [`decrypt_failed`] when it does not open, logged, as a read that decrypts gives it.
pub(crate) fn open_sealed(facade: &EntityFacade, entity_name: &str, name: &str, stored: &str, pk: &[String]) -> Value {
    let opened = facade.with_entity(entity_name, |entity, _, _| {
        let fields = encrypted_fields(entity);
        let Some(field) = fields.iter().find(|field| field.name == name) else {
            return Err(Error::new(format!("{name} is not an encrypted field of {entity_name}")));
        };
        let Some(keys) = facade.field_keys()? else {
            return Err(Error::new("field encryption is off (no entity-facade@crypt-pass)"));
        };
        let plain = counted_open(
            &keys,
            &FieldAd {
                entity: field.entity,
                field: field.field,
                pk,
            },
            stored,
        )?;
        Ok((field.entity.to_string(), field.field.to_string(), plain, keys))
    });
    // logged outside the definition's lock: the log reads the field's own definition
    let opened = opened.and_then(|(stored_in, stored_field, plain, keys)| {
        facade.log_decrypt(&stored_in, &stored_field, pk, stored, &plain, Some(&keys))?;
        Ok(plain)
    });
    match opened {
        Ok(plain) => Value::string(plain),
        Err(err) => {
            tracing::error!(error = %err, "Error decrypting field {name} of entity {entity_name}");
            Value::string(decrypt_failed())
        }
    }
}

#[cfg(test)]
thread_local! {
    /// How many `v2` values this thread opened, for the tests of when a read decrypts.
    pub(crate) static OPENED: Cell<u64> = const { Cell::new(0) };
}

/// [`open_v2`], counted in tests.
fn counted_open(keys: &FieldKeys, ad: &FieldAd<'_>, stored: &str) -> Result<String, Error> {
    #[cfg(test)]
    OPENED.with(|opened| opened.set(opened.get() + 1));
    open_v2(keys, ad, stored)
}

fn encrypt_fields(facade: &EntityFacade, entity: &EntityDefinition, mut values: FieldMap) -> Result<FieldMap, Error> {
    if !has_encrypted(entity) {
        return Ok(values);
    }
    // a blind index is the facade's alone to write: one a caller gives is dropped (plans/archive/Sealed-Secrets.md §3.2)
    for field in entity.fields.iter().filter(|field| field.blind_index) {
        values.remove(blind_index_name(&field.name).as_str());
    }
    // the keys are asked for only when an encrypted field has a value to seal: a row that gives none (seed data of a
    // boot with no field key, as the browser build's before `moqui operator init`) writes with no key at all
    let mut given = false;
    for field in entity.fields.iter().filter(|field| field.encrypt) {
        if take_string(entity, &field.name, &values)?.is_some() {
            given = true;
            break;
        }
    }
    if !given {
        for field in entity.fields.iter().filter(|field| field.blind_index) {
            if values.contains_key(field.name.as_str()) {
                values.insert(Arc::from(blind_index_name(&field.name).as_str()), Value::Null);
            }
        }
        return Ok(values);
    }
    let Some(keys) = facade.field_keys()? else {
        // field encryption off: a value is stored as it is given, but a whole `v2` envelope (a backup or replica of a
        // server that encrypts) is refused, naming the field, never kept as if its ciphertext were the value
        for field in entity.fields.iter().filter(|field| field.encrypt) {
            if take_string(entity, &field.name, &values)?.is_some_and(|text| crate::entity::crypto::looks_sealed(&text))
            {
                return Err(Error::new(format!(
                    "{}.{} is given as ciphertext, and field encryption is off here (no entity-facade@crypt-pass): it \
                     is not written",
                    entity.full_name, field.name
                )));
            }
        }
        return Ok(values);
    };
    let pk = pk_texts(&entity.pk_field_names(), &values);
    for field in &entity.fields {
        if !field.encrypt {
            continue;
        }
        let Some(plain) = take_string(entity, &field.name, &values)? else {
            if field.blind_index && values.contains_key(field.name.as_str()) {
                values.insert(Arc::from(blind_index_name(&field.name).as_str()), Value::Null);
            }
            continue;
        };
        if is_decrypt_failed(&plain) {
            return Err(Error::new(format!(
                "To prevent data loss, not allowing decrypt failed placeholder for field {} of entity {}",
                field.name, entity.full_name
            )));
        }
        let Some(pk) = pk.as_deref() else {
            return Err(Error::new(format!(
                "field {} of entity {} is encrypted under its row's primary key, which this write does not carry",
                field.name, entity.full_name
            )));
        };
        let ad = FieldAd {
            entity: &entity.full_name,
            field: &field.name,
            pk,
        };
        // A value as a read left it ([`seal_read`]), written back to the row it was read from, or a backup's or a
        // replica's stored text loaded on its own row: it opens here, so it is kept as it is stored
        // (plans/archive/Sealed-Secrets.md §3.5, §3.10). A whole envelope that does not open (another keyring's, or one moved to
        // another row) is refused, naming the field, never sealed again as if its text were the value; the value's
        // own reads never hand one to a write.
        let kept = is_v2(&plain).then(|| counted_open(&keys, &ad, &plain).ok()).flatten();
        if kept.is_none() && crate::entity::crypto::looks_sealed(&plain) {
            return Err(Error::new(format!(
                "{}.{} is given as ciphertext that does not open under this server's keyring for this record (a \
                 backup or replica of another keyring, or a value moved to another record): it is not written",
                entity.full_name, field.name
            )));
        }
        if field.blind_index {
            let index = blind_index(&keys, &entity.full_name, &field.name, kept.as_deref().unwrap_or(&plain));
            values.insert(Arc::from(blind_index_name(&field.name).as_str()), Value::string(index));
        }
        if kept.is_some() {
            continue;
        }
        let stored = seal_v2(&keys, &ad, &plain);
        values.insert(Arc::from(field.name.as_str()), Value::string(stored));
    }
    Ok(values)
}

/// The names in a row of `entity` that hold a blind index: an entity's `<field>Bidx` columns, or a view's aliases of
/// them. A read leaves them out of the value it answers: only a find compares them.
fn blind_index_columns(entity: &EntityDefinition) -> Vec<&str> {
    if entity.is_view {
        entity
            .aliases
            .iter()
            .filter(|alias| alias.is_blind_index)
            .map(|alias| alias.name.as_str())
            .collect()
    } else {
        entity
            .fields
            .iter()
            .filter(|field| is_blind_index_of(entity, &field.name))
            .map(|field| field.name.as_str())
            .collect()
    }
}

/// How the placeholder of every process begins ([`decrypt_failed`]), as Java's `FieldInfo.decryptFailedMagicString`.
pub const DECRYPT_FAILED_PREFIX: &str = "_DECRYPT_FAILED_";

/// The placeholder an encrypted field that could not be decrypted reads as: [`DECRYPT_FAILED_PREFIX`] and a part made at
/// random by each process, so it is no fixed text that is known before it is shown. It is never a value to use: a check
/// asks [`is_decrypt_failed`], which knows another process's placeholder too.
#[must_use]
pub fn decrypt_failed() -> &'static str {
    static PLACEHOLDER: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PLACEHOLDER.get_or_init(|| {
        let mut random = [0u8; 16];
        moqui_vault::rng::Rng::fill(&mut moqui_vault::rng::OsRng, &mut random);
        let hex: String = random.iter().map(|byte| format!("{byte:02x}")).collect();
        format!("{DECRYPT_FAILED_PREFIX}{hex}")
    })
}

/// Whether `text` is the placeholder of a value that could not be decrypted, this process's or another's (an earlier
/// start, another member of a cluster): the one check of it, for a write, a comparison and every use of a secret.
#[must_use]
pub fn is_decrypt_failed(text: &str) -> bool {
    text.starts_with(DECRYPT_FAILED_PREFIX)
}

/// The text of each of `names` in `values`, in order, as the associated data of a `v2` value holds them; `None` when
/// one is missing or null.
pub(crate) fn pk_texts<S: AsRef<str>>(names: &[S], values: &FieldMap) -> Option<Vec<String>> {
    if names.is_empty() {
        return None;
    }
    names
        .iter()
        .map(|name| present(values.get(name.as_ref())).map(audit_value_text))
        .collect()
}

fn decrypt_fields(facade: &EntityFacade, entity: &EntityDefinition, values: FieldMap) -> Result<FieldMap, Error> {
    open_read(facade, entity, values, false).map(|(values, _)| values)
}

/// A row as read: each encrypted value decrypted, or with `lazy` each `v2` value left as stored and named in the list
/// returned, with the key it is bound to ([`seal_read`]).
fn open_read(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    mut values: FieldMap,
    lazy: bool,
) -> Result<(FieldMap, Vec<SealedRead>), Error> {
    let mut sealed = Vec::new();
    let fields = encrypted_fields(entity);
    if fields.is_empty() {
        return Ok((values, sealed));
    }
    for name in blind_index_columns(entity) {
        values.remove(name);
    }
    // proposed code that is tried in a sim, whose reads no cache keeps, has no secret of the database's
    if moqui_lib::proposal::services_held() && facade.sim_active() {
        for field in fields {
            if take_string(entity, field.name, &values)?.is_some() {
                values.insert(Arc::from(field.name), Value::string(decrypt_failed()));
            }
        }
        return Ok((values, sealed));
    }
    let encrypts = facade.has_crypt();
    // loaded only for a v2 value, so a read of Java's formats alone never needs the keyring
    let mut keys: Option<Result<Option<Arc<FieldKeys>>, Error>> = None;
    for field in fields {
        let name = field.name;
        let Some(stored) = take_string(entity, name, &values)? else {
            continue;
        };
        if is_v2(&stored) && lazy {
            match pk_texts(&field.pk_names, &values) {
                Some(pk) => sealed.push(SealedRead {
                    name: Arc::from(name),
                    pk: pk.into(),
                }),
                None => {
                    tracing::error!(
                        "Error decrypting field {name} of entity {}: read without the primary key of {} its value is \
                         bound to",
                        entity.full_name,
                        field.entity
                    );
                    values.insert(Arc::from(name), Value::string(decrypt_failed()));
                }
            }
            continue;
        }
        if is_v2(&stored) {
            let held = keys.get_or_insert_with(|| facade.field_keys());
            let opened = match held {
                Ok(Some(keys)) => match pk_texts(&field.pk_names, &values) {
                    Some(pk) => counted_open(
                        keys,
                        &FieldAd {
                            entity: field.entity,
                            field: field.field,
                            pk: &pk,
                        },
                        &stored,
                    )
                    .and_then(|plain| {
                        facade.log_decrypt(field.entity, field.field, &pk, &stored, &plain, Some(keys))?;
                        Ok(plain)
                    }),
                    None => Err(Error::new(format!(
                        "field {name} of {} is read without the primary key of {} its value is bound to",
                        entity.full_name, field.entity
                    ))),
                },
                Ok(None) => Err(Error::new("field encryption is off (no entity-facade@crypt-pass)")),
                Err(err) => Err(Error::new(err.message().to_string())),
            };
            match opened {
                Ok(plain) => {
                    values.insert(Arc::from(name), Value::string(plain));
                }
                Err(err) => {
                    tracing::error!(error = %err, "Error decrypting field {name} of entity {}", entity.full_name);
                    values.insert(Arc::from(name), Value::string(decrypt_failed()));
                }
            }
            continue;
        }
        // An entity marked "v2 only" holds no value in a format of Moqui Java: one there now was put by a writer of
        // the database, and is neither Java's ciphertext nor plaintext (plans/archive/Sealed-Secrets.md §3.2, No fallback).
        if facade.is_v2_only(field.entity) {
            tracing::error!(
                "Field {name} of entity {} holds a value that is not v2, and {} is marked v2 only: not read",
                entity.full_name,
                field.entity
            );
            values.insert(Arc::from(name), Value::string(decrypt_failed()));
            continue;
        }
        if !encrypts {
            continue;
        }
        // refused unless a migration asks for it (crypt-read-java)
        match facade.java_plain(&stored) {
            Ok(plain) => {
                let pk = pk_texts(&field.pk_names, &values).unwrap_or_default();
                if let Err(err) = facade.log_decrypt(field.entity, field.field, &pk, &stored, &plain, None) {
                    tracing::error!(error = %err, "Field {name} of entity {} not read", entity.full_name);
                    values.insert(Arc::from(name), Value::string(decrypt_failed()));
                    continue;
                }
                values.insert(Arc::from(name), Value::string(plain));
            }
            // A value with no colon that is not hex was stored as plaintext: read as it is only while a migration
            // asks for it (crypt-read-plain), and logged, as a writer of the database could have put it there.
            Err(_) if !stored.contains(':') && !is_hex_ciphertext(&stored) && facade.crypt_read_plain() => {
                tracing::warn!(
                    "Field {name} of entity {} holds text that is not ciphertext; read as it is (crypt-read-plain)",
                    entity.full_name
                );
            }
            Err(_) if !stored.contains(':') && !is_hex_ciphertext(&stored) => {
                tracing::error!(
                    "Field {name} of entity {} holds text that is not ciphertext; not read (crypt-read-plain is off)",
                    entity.full_name
                );
                values.insert(Arc::from(name), Value::string(decrypt_failed()));
            }
            // As Java's `FieldInfo`, the read goes on with a clear placeholder, which a write refuses.
            Err(err) => {
                tracing::error!(error = %err, "Error decrypting field {name} of entity {}", entity.full_name);
                values.insert(Arc::from(name), Value::string(decrypt_failed()));
            }
        }
    }
    Ok((values, sealed))
}

/// A find condition on an encrypted field (plans/archive/Sealed-Secrets.md §3.2, Conditions). A `v2` value has a random nonce,
/// so nothing compares it in the database: a field found by value (`index="blind"`) is compared through its blind index,
/// by `equals` and `in` only, under every key version held; a comparison with null (`is null`, `is not null`) is kept;
/// any other comparison of an encrypted field is refused, naming the field. A condition that names another entity's
/// field is left as it is.
///
/// The blind index finds a row by an HMAC of its value, which a writer of the database could copy from one row to
/// another: each `equals` or `in` of a blind field that every row answered must meet (the condition itself, or a part of
/// its top `and`) is returned too, and the find drops a row whose decrypted value is not one of those
/// ([`BlindCheck`]).
pub(super) fn encrypt_condition(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    condition: Option<Condition>,
) -> Result<(Option<Condition>, Vec<BlindCheck>), Error> {
    let Some(condition) = condition else {
        return Ok((None, Vec::new()));
    };
    let fields = encrypted_fields(entity);
    if fields.is_empty() {
        return Ok((Some(condition), Vec::new()));
    }
    // encryption off: no crypt pass and no keyring, so the stored values are the plain ones
    if facade.crypt().is_none() && !facade.has_field_key_source() {
        return Ok((Some(condition), Vec::new()));
    }
    let context = ConditionSeal {
        facade,
        entity: &entity.full_name,
        fields: &fields,
        keys: std::cell::OnceCell::new(),
        checks: std::cell::RefCell::new(Vec::new()),
    };
    let condition = context.apply(condition, true)?;
    Ok((Some(condition), context.checks.into_inner()))
}

/// An `equals` or `in` of a field found by value that every row a find answers must meet: the row's decrypted value of
/// `name` is one of `values` ([`encrypt_condition`]).
#[derive(Debug, Clone)]
pub(super) struct BlindCheck {
    pub name: String,
    pub values: Vec<String>,
}

impl BlindCheck {
    /// Whether a decrypted row meets the check.
    pub(super) fn holds(&self, row: &FieldMap) -> bool {
        row.get(self.name.as_str())
            .and_then(Value::as_str)
            .is_some_and(|value| self.answers(value))
    }

    /// Whether `value`, opened, is one asked for; never the placeholder of one that did not open.
    fn answers(&self, value: &str) -> bool {
        !is_decrypt_failed(value) && self.values.iter().any(|wanted| wanted == value)
    }

    /// [`Self::holds`] for a row a find read with its `v2` values left stored ([`seal_read`]): the field checked is
    /// opened for the check, and not kept open.
    pub(super) fn holds_sealed(
        &self,
        facade: &EntityFacade,
        entity_name: &str,
        row: &FieldMap,
        sealed: &[SealedRead],
    ) -> bool {
        let Some(read) = sealed.iter().find(|read| *read.name == *self.name) else {
            return self.holds(row);
        };
        let Some(stored) = row.get(self.name.as_str()).and_then(Value::as_str) else {
            return false;
        };
        let opened = open_sealed(facade, entity_name, &self.name, stored, &read.pk);
        opened.as_str().is_some_and(|value| self.answers(value))
    }
}

struct ConditionSeal<'a> {
    facade: &'a EntityFacade,
    entity: &'a str,
    fields: &'a [EncryptedField<'a>],
    keys: std::cell::OnceCell<Option<Arc<FieldKeys>>>,
    checks: std::cell::RefCell<Vec<BlindCheck>>,
}

impl ConditionSeal<'_> {
    fn field(&self, field: &FieldRef) -> Option<&EncryptedField<'_>> {
        if field.entity_alias.is_some() {
            return None;
        }
        self.fields.iter().find(|encrypted| encrypted.name == field.name)
    }

    fn refused(&self, field: &EncryptedField<'_>, what: &str) -> Error {
        let how = if field.blind_index {
            "only equals and in through its blind index"
        } else {
            "only is null and is not null"
        };
        Error::new(format!(
            "field {} of entity {} is encrypted: a find cannot {what} it, {how} (plans/archive/Sealed-Secrets.md §3.2)",
            field.name, self.entity
        ))
    }

    fn keys(&self) -> Result<Option<Arc<FieldKeys>>, Error> {
        if let Some(keys) = self.keys.get() {
            return Ok(keys.clone());
        }
        let keys = self.facade.field_keys()?;
        Ok(self.keys.get_or_init(|| keys).clone())
    }

    /// `field` equal to one of `values` (strings) through its blind index, or `None` when field encryption is off and
    /// the stored value is the plain one.
    fn index_condition(
        &self,
        field: &EncryptedField<'_>,
        values: &[String],
        top: bool,
    ) -> Result<Option<Condition>, Error> {
        let Some(keys) = self.keys()? else {
            return Ok(None);
        };
        let Some(index_name) = field.index_name.as_deref() else {
            return Err(self.refused(field, "compare (its view has no alias of its blind index)"));
        };
        let indexes: Vec<Value> = values
            .iter()
            .flat_map(|plain| blind_indexes(&keys, field.entity, field.field, plain))
            .map(Value::string)
            .collect();
        if top {
            self.checks.borrow_mut().push(BlindCheck {
                name: field.name.to_string(),
                values: values.to_vec(),
            });
        }
        Ok(Some(Condition::In(FieldRef::new(index_name), indexes)))
    }

    fn equals(&self, field: FieldRef, value: Value, top: bool) -> Result<Condition, Error> {
        let Some(found) = self.field(&field) else {
            return Ok(Condition::Equals(field, value));
        };
        if value.is_null() {
            return Ok(Condition::Equals(field, value));
        }
        let Some(plain) = value.as_str() else {
            return Err(self.refused(found, "compare a value that is not text with"));
        };
        if !found.blind_index {
            return Err(self.refused(found, "compare a value with"));
        }
        Ok(self
            .index_condition(found, &[plain.to_string()], top)?
            .unwrap_or(Condition::Equals(field, value)))
    }

    fn within(&self, field: FieldRef, values: Vec<Value>, top: bool) -> Result<Condition, Error> {
        let Some(found) = self.field(&field) else {
            return Ok(Condition::In(field, values));
        };
        if !found.blind_index {
            return Err(self.refused(found, "compare a list of values with"));
        }
        let mut plains = Vec::with_capacity(values.len());
        let mut has_null = false;
        for value in &values {
            match value.as_str() {
                Some(plain) => plains.push(plain.to_string()),
                None if value.is_null() => has_null = true,
                None => return Err(self.refused(found, "compare a value that is not text with")),
            }
        }
        // a null in the list cannot be checked on the row, so the check is left to the database alone
        let Some(index) = self.index_condition(found, &plains, top && !has_null)? else {
            return Ok(Condition::In(field, values));
        };
        Ok(if has_null {
            Condition::Or(vec![index, Condition::IsNull(field)])
        } else {
            index
        })
    }

    /// A comparison of `field` that only a null value may make on an encrypted field.
    fn compare(&self, field: &FieldRef, value: &Value, what: &str) -> Result<(), Error> {
        match self.field(field) {
            Some(found) if !value.is_null() => Err(self.refused(found, what)),
            _ => Ok(()),
        }
    }

    /// A condition that names `field` in a way no encrypted field takes.
    fn never(&self, field: &FieldRef, what: &str) -> Result<(), Error> {
        match self.field(field) {
            Some(found) => Err(self.refused(found, what)),
            None => Ok(()),
        }
    }

    fn apply(&self, condition: Condition, top: bool) -> Result<Condition, Error> {
        Ok(match condition {
            Condition::Equals(field, value) => self.equals(field, value, top)?,
            Condition::In(field, values) => self.within(field, values, top)?,
            Condition::NotEquals(field, value) => {
                self.compare(&field, &value, "compare a value with (not equals)")?;
                Condition::NotEquals(field, value)
            }
            Condition::Less(field, value) => {
                self.compare(&field, &value, "order")?;
                Condition::Less(field, value)
            }
            Condition::Greater(field, value) => {
                self.compare(&field, &value, "order")?;
                Condition::Greater(field, value)
            }
            Condition::LessEqual(field, value) => {
                self.compare(&field, &value, "order")?;
                Condition::LessEqual(field, value)
            }
            Condition::GreaterEqual(field, value) => {
                self.compare(&field, &value, "order")?;
                Condition::GreaterEqual(field, value)
            }
            Condition::Like(field, value) => {
                self.never(&field, "match a pattern (like) on")?;
                Condition::Like(field, value)
            }
            Condition::NotLike(field, value) => {
                self.never(&field, "match a pattern (not like) on")?;
                Condition::NotLike(field, value)
            }
            Condition::Contains(field, value) => {
                self.never(&field, "search the text (contains) of")?;
                Condition::Contains(field, value)
            }
            Condition::NotContains(field, value) => {
                self.never(&field, "search the text (not contains) of")?;
                Condition::NotContains(field, value)
            }
            Condition::Begins(field, value) => {
                self.never(&field, "match the start (begins) of")?;
                Condition::Begins(field, value)
            }
            Condition::Between(field, low, high) => {
                self.never(&field, "take a range (between) of")?;
                Condition::Between(field, low, high)
            }
            Condition::NotBetween(field, low, high) => {
                self.never(&field, "take a range (not between) of")?;
                Condition::NotBetween(field, low, high)
            }
            Condition::NotIn(field, values) => {
                self.never(&field, "compare a list of values with (not in)")?;
                Condition::NotIn(field, values)
            }
            Condition::FullText(field, value) => {
                self.never(&field, "search the full text of")?;
                Condition::FullText(field, value)
            }
            Condition::CompareFields(left, op, right) => {
                self.never(&left, "compare another field with")?;
                self.never(&right, "compare another field with")?;
                Condition::CompareFields(left, op, right)
            }
            Condition::Bound(field, op) => {
                self.never(&field, "bind a value later to")?;
                Condition::Bound(field, op)
            }
            Condition::IgnoreCase(inner) => {
                if let Some(field) = compared_field(&inner) {
                    self.never(field, "compare ignoring case")?;
                }
                Condition::IgnoreCase(inner)
            }
            Condition::And(list) => Condition::And(
                list.into_iter()
                    .map(|inner| self.apply(inner, top))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Condition::Or(list) => Condition::Or(
                list.into_iter()
                    .map(|inner| self.apply(inner, false))
                    .collect::<Result<Vec<_>, _>>()?,
            ),
            Condition::Not(inner) => Condition::Not(Box::new(self.apply(*inner, false)?)),
            other => other,
        })
    }
}

/// The field an `ignore-case` comparison is made on.
fn compared_field(condition: &Condition) -> Option<&FieldRef> {
    match condition {
        Condition::Equals(field, _)
        | Condition::NotEquals(field, _)
        | Condition::Less(field, _)
        | Condition::Greater(field, _)
        | Condition::LessEqual(field, _)
        | Condition::GreaterEqual(field, _)
        | Condition::In(field, _)
        | Condition::NotIn(field, _)
        | Condition::Between(field, _, _)
        | Condition::NotBetween(field, _, _)
        | Condition::Like(field, _)
        | Condition::NotLike(field, _)
        | Condition::Contains(field, _)
        | Condition::NotContains(field, _)
        | Condition::Begins(field, _)
        | Condition::CompareFields(field, _, _) => Some(field),
        _ => None,
    }
}

/// The encrypted field `name` of `entity` names, when it is one: a find refuses to order or group by it
/// (plans/archive/Sealed-Secrets.md §3.2).
pub(super) fn is_encrypted_name(entity: &EntityDefinition, name: &str) -> bool {
    encrypted_fields(entity).iter().any(|field| field.name == name)
}

/// Whether `entity` has an encrypted field, or a view an alias of one.
pub(super) fn has_encrypted_name(entity: &EntityDefinition) -> bool {
    !encrypted_fields(entity).is_empty()
}

/// An encrypted field of an entity, or a view's alias of one: the name a row holds it by, the entity and field its
/// `v2` value is bound to, and the names in the row that hold that entity's primary key, in its definition order.
struct EncryptedField<'a> {
    name: &'a str,
    entity: &'a str,
    field: &'a str,
    pk_names: Vec<&'a str>,
    blind_index: bool,
    /// For a field found by value, the name in the row that holds its blind index.
    index_name: Option<String>,
}

/// The encrypted fields: an entity's `encrypt` fields, or a view's aliases of one (Java copies `encrypt` to the alias;
/// [`moqui_db::model::FieldAlias::encrypt_key`] names the aliases that hold the member's key).
fn encrypted_fields(entity: &EntityDefinition) -> Vec<EncryptedField<'_>> {
    if entity.is_view {
        entity
            .aliases
            .iter()
            .filter(|alias| alias.encrypt && alias.function.is_none())
            .map(|alias| EncryptedField {
                name: alias.name.as_str(),
                entity: alias.member_entity.as_deref().unwrap_or(""),
                field: alias.field_name(),
                pk_names: alias.encrypt_key.iter().map(String::as_str).collect(),
                blind_index: alias.blind_index,
                index_name: alias.blind_index_alias.clone(),
            })
            .collect()
    } else {
        let pk_names = entity.pk_field_names();
        entity
            .fields
            .iter()
            .filter(|field| field.encrypt)
            .map(|field| EncryptedField {
                name: field.name.as_str(),
                entity: entity.full_name.as_str(),
                field: field.name.as_str(),
                pk_names: pk_names.clone(),
                blind_index: field.blind_index,
                index_name: field.blind_index.then(|| blind_index_name(&field.name)),
            })
            .collect()
    }
}

/// The names a find of `entity` must read beside `selected` so each encrypted field selected can be decrypted: the
/// primary key its `v2` value is bound to (plans/archive/Sealed-Secrets.md §3.2). Empty when `selected` is empty (every field)
/// or names no encrypted field.
pub(super) fn key_names_for(entity: &EntityDefinition, selected: &[String]) -> Vec<String> {
    if selected.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    for field in encrypted_fields(entity) {
        if !selected.iter().any(|name| name == field.name) {
            continue;
        }
        for name in field.pk_names {
            if !selected.iter().any(|held| held == name) && !out.iter().any(|held| held == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

fn has_encrypted(entity: &EntityDefinition) -> bool {
    entity.fields.iter().any(|field| field.encrypt)
}

fn take_string(entity: &EntityDefinition, field: &str, values: &FieldMap) -> Result<Option<String>, Error> {
    let Some(value) = values.get(field) else {
        return Ok(None);
    };
    if value.is_null() {
        return Ok(None);
    }
    match value.as_str() {
        Some(text) => Ok(Some(text.to_string())),
        None => Err(Error::new(format!(
            "The encrypt attribute was set to true on non-String field {field} of entity {}",
            entity.full_name
        ))),
    }
}

pub(super) fn is_hex_ciphertext(value: &str) -> bool {
    // Same acceptance as crypto::parse_hex, including an empty string.
    let bytes = value.as_bytes();
    bytes.len().is_multiple_of(2) && bytes.iter().all(u8::is_ascii_hexdigit)
}

/// The audit log of a write (plans/archive/Data-Model-Review.md F6, fault S8): one `EntityAuditLog` row a logged field, as Java
/// writes them, and also for a delete (a row a field with a stored value, its value as the old one), which Java does
/// not log. The rows of one write share a `changeId`, the first row's id, a `changeOperation` and one `changedDate`, and
/// the rows of one transaction a `changedInTransactionId`. A json field has a row a key: `values` of an update has the
/// keys it changes, a removed one with null.
fn audit_log(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    operation: &str,
    values: &FieldMap,
    stored: Option<&FieldMap>,
) -> Result<(), Error> {
    if facade.flags().disable_audit_log || facade.sim_active() {
        return Ok(());
    }
    if entity.full_name == AUDIT_ENTITY {
        return Ok(());
    }
    // only a field the write has is logged, but for a delete, which logs what it removes
    let delete = operation == "delete";
    if !entity.fields.iter().any(|field| {
        (delete || values.contains_key(field.name.as_str()))
            && field
                .enable_audit_log
                .as_deref()
                .is_some_and(|flag| field_selected(operation, flag))
    }) {
        return Ok(());
    }
    let pk_names = entity.pk_field_names();
    if pk_names.is_empty() || pk_names.iter().any(|name| values.get(*name).is_none_or(Value::is_null)) {
        return Ok(());
    }
    let old = match stored {
        Some(row) if operation == "update" => row.clone(),
        _ if operation == "update" || delete => stored_row(facade, entity, values)?,
        _ => BTreeMap::new(),
    };
    // a delete of a row that is not there logs nothing
    if delete && old.is_empty() {
        return Ok(());
    }
    let mut change = AuditChange {
        id: None,
        transaction_id: String::new(),
        operation,
        date: changed_now(),
        identity: super::audit_identity::capture(entity, values, &old, delete)?,
    };
    for field in &entity.fields {
        let Some(flag) = field.enable_audit_log.as_deref() else {
            continue;
        };
        if !field_selected(operation, flag) {
            continue;
        }
        let (new_value, old_value) = if delete {
            (None, old.get(field.name.as_str()))
        } else {
            if !values.contains_key(field.name.as_str()) {
                continue;
            }
            (values.get(field.name.as_str()), old.get(field.name.as_str()))
        };
        if !field.is_json() {
            audit_change(
                facade,
                entity,
                field,
                None,
                values,
                &mut change,
                flag,
                new_value,
                old_value,
            )?;
            continue;
        }
        // one row a key: an update has the keys it changes, a delete removes each one there is
        let keys = match if delete { old_value } else { new_value } {
            Some(Value::Map(entries)) => entries.keys().cloned().collect::<Vec<_>>(),
            _ => continue,
        };
        for key in &keys {
            let of = |document: Option<&Value>| match document {
                Some(Value::Map(entries)) => entries.get(key).cloned(),
                _ => None,
            };
            let (new_value, old_value) = (of(new_value), of(old_value));
            audit_change(
                facade,
                entity,
                field,
                Some(key),
                values,
                &mut change,
                flag,
                new_value.as_ref(),
                old_value.as_ref(),
            )?;
        }
    }
    Ok(())
}

/// The row of [`audit_log`] for one field, or for the key `key` of a json field, named `field.key`, when it is a change
/// to log.
#[allow(clippy::too_many_arguments)]
fn audit_change(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    field: &FieldDefinition,
    key: Option<&str>,
    values: &FieldMap,
    change: &mut AuditChange<'_>,
    flag: &str,
    new_value: Option<&Value>,
    old_value: Option<&Value>,
) -> Result<(), Error> {
    let operation = change.operation;
    if operation == "delete" && old_value.is_none_or(Value::is_null) {
        return Ok(());
    }
    if operation == "create" && new_value.is_none_or(Value::is_null) {
        return Ok(());
    }
    // "update" does not log the first non-null value. That is the initial set.
    if operation == "update" && flag == "update" && old_value.is_none_or(Value::is_null) {
        return Ok(());
    }
    if operation == "update" && same_stored(old_value, new_value) {
        return Ok(());
    }
    // An encrypted field's copy is bound to the audit row it is written in, whose key is taken first
    // (plans/archive/Sealed-Secrets.md §3.2): a copy put back into the live row, or into another audit row, does not open.
    // The first row's key is taken first too: it is the change's id.
    let audit_id = if field.encrypt || change.id.is_none() {
        Some(super::sequence::assign_primary(facade, AUDIT_ENTITY, &FieldMap::new())?.1)
    } else {
        None
    };
    if change.id.is_none() {
        change.id.clone_from(&audit_id);
        // the transaction the rows are written in, which is their own entity's: with none, one for this write
        change.transaction_id = facade.transactions_for(AUDIT_ENTITY)?.transaction_id()?;
    }
    let bound = audit_id
        .as_deref()
        .filter(|_| field.encrypt)
        .map(|audit_id| AuditBound {
            entity: &entity.full_name,
            field: &field.name,
            audit_id,
        });
    let new_text = audit_text(facade, bound.as_ref(), AuditSide::New, new_value)?;
    let old_text = audit_text(facade, bound.as_ref(), AuditSide::Old, old_value)?;
    let name = key.map_or_else(|| field.name.clone(), |key| key_name(&field.name, key));
    insert_audit(facade, entity, &name, values, change, audit_id, new_text, old_text)
}

/// Give an audit row code writes itself, a change the entities' own log does not have, the id of the transaction it is
/// written in when it names none. A null is one its source does not know, as a data load's, and stays.
pub(super) fn name_transaction(facade: &EntityFacade, entity_name: &str, values: &mut FieldMap) -> Result<(), Error> {
    if entity_name == AUDIT_ENTITY
        && !values.contains_key(AUDIT_TRANSACTION)
        && !crate::entity::WriteSwitches::current().preserve_source_stamps
    {
        let id = facade.transactions_for(AUDIT_ENTITY)?.transaction_id()?;
        values.insert(AUDIT_TRANSACTION.into(), Value::string(id));
    }
    Ok(())
}

/// What the audit rows of one write share.
struct AuditChange<'a> {
    /// The first row's `auditHistorySeqId`, once it is taken.
    id: Option<String>,
    /// The transaction's id, taken with the first row.
    transaction_id: String,
    operation: &'a str,
    date: Value,
    identity: super::audit_identity::Identity,
}

/// Whether a field with the audit `flag` is logged on `operation`. Every flag logs a delete: the values it removes.
fn field_selected(operation: &str, flag: &str) -> bool {
    match flag {
        "true" => operation == "create" || operation == "update" || operation == "delete",
        "create" => operation == "create" || operation == "delete",
        "update" => operation == "update" || operation == "delete",
        _ => false,
    }
}

fn stored_row(facade: &EntityFacade, entity: &EntityDefinition, values: &FieldMap) -> Result<FieldMap, Error> {
    let _guard = RawReadGuard::enter();
    let mut find = facade.find(&entity.full_name)?;
    for name in entity.pk_field_names() {
        let Some(value) = values.get(name).cloned() else {
            return Ok(BTreeMap::new());
        };
        find = find.eq(name, value);
    }
    Ok(find.one()?.map(|row| row.fields().clone()).unwrap_or_default())
}

fn same_stored(old: Option<&Value>, new: Option<&Value>) -> bool {
    match (present(old), present(new)) {
        (None, None) => true,
        (Some(Value::Decimal(left)), Some(Value::Decimal(right))) => decimal_compare(*left, *right) == Ordering::Equal,
        (Some(left), Some(right)) => to_plain_string(left) == to_plain_string(right),
        _ => false,
    }
}

fn present(value: Option<&Value>) -> Option<&Value> {
    value.filter(|item| !item.is_null())
}

/// What an audit copy of an encrypted field is bound to: its entity and field, and the audit row it is written in.
struct AuditBound<'a> {
    entity: &'a str,
    field: &'a str,
    audit_id: &'a str,
}

/// Which of an audit row's two values a copy is: a copy of the old value moved into the new one's column does not open.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AuditSide {
    Old,
    New,
}

impl AuditSide {
    fn label(self) -> &'static str {
        match self {
            Self::Old => "old",
            Self::New => "new",
        }
    }

    /// The column of the audit row that holds this side.
    #[must_use]
    pub fn column(self) -> &'static str {
        match self {
            Self::Old => "oldValueText",
            Self::New => "newValueText",
        }
    }
}

/// The marker an audit row holds in place of a sealed copy longer than its column takes, with the copy's length: a
/// ciphertext is never clipped, since a clipped one opens to nothing (plans/archive/Sealed-Secrets.md §3.2).
pub const AUDIT_TOO_LONG: &str = "_ENCRYPTED_VALUE_NOT_KEPT_:";

/// The entity a copy of a field of `entity` in the audit log is bound to: `audit:<entity>`, apart from the live row's.
fn audit_domain(entity: &str) -> String {
    format!("audit:{entity}")
}

/// The associated data of an audit copy: `audit:<entity>`, the field, and the audit row's key with the side.
fn audit_ad<'a>(domain: &'a str, field: &'a str, pk: &'a [String]) -> FieldAd<'a> {
    FieldAd {
        entity: domain,
        field,
        pk,
    }
}

fn audit_text(
    facade: &EntityFacade,
    encrypt_field: Option<&AuditBound<'_>>,
    side: AuditSide,
    value: Option<&Value>,
) -> Result<Option<String>, Error> {
    let Some(value) = present(value) else {
        return Ok(None);
    };
    // A decimal read back from the database carries the column scale (10.000000); the audit text is the plain value (10).
    // A computed decimal keeps its scale (-3.40); one read from the database has none left (see params::map_row).
    let plain = audit_value_text(value);
    let Some(bound) = encrypt_field else {
        return Ok(Some(clip_text(&plain)));
    };
    let Some(keys) = facade.field_keys()? else {
        return Ok(Some(clip_text(&plain)));
    };
    let domain = audit_domain(bound.entity);
    let pk = [bound.audit_id.to_string(), side.label().to_string()];
    let sealed = seal_v2(&keys, &audit_ad(&domain, bound.field, &pk), &plain);
    if sealed.chars().nth(TEXT_LIMIT).is_some() {
        return Ok(Some(format!("{AUDIT_TOO_LONG}{}", sealed.chars().count())));
    }
    Ok(Some(sealed))
}

/// The text of a sealed audit copy (`v2`) of `field` of `entity`, held in the audit row `audit_id` as `side`; also a
/// copy written before the audit row's key was its associated data, bound to the live row's key (`live_pk`).
///
/// # Errors
///
/// No field key, or a copy that does not open under either.
pub fn open_audit_copy(
    facade: &EntityFacade,
    entity: &str,
    field: &str,
    audit_id: &str,
    side: AuditSide,
    live_pk: &[String],
    stored: &str,
) -> Result<String, Error> {
    let Some(keys) = facade.field_keys()? else {
        return Err(Error::new("field encryption is off (no entity-facade@crypt-pass)"));
    };
    let domain = audit_domain(entity);
    let pk = [audit_id.to_string(), side.label().to_string()];
    open_v2(&keys, &audit_ad(&domain, field, &pk), stored)
        .or_else(|_| open_v2(&keys, &audit_ad(&domain, field, live_pk), stored))
}

/// Seal `plain` as the audit copy `side` of `field` of `entity` in the audit row `audit_id`, for a rewrap; the marker
/// when it is longer than the column takes.
///
/// # Errors
///
/// No field key.
pub fn seal_audit_copy(
    facade: &EntityFacade,
    entity: &str,
    field: &str,
    audit_id: &str,
    side: AuditSide,
    plain: &str,
) -> Result<String, Error> {
    let bound = AuditBound {
        entity,
        field,
        audit_id,
    };
    audit_text(facade, Some(&bound), side, Some(&Value::string(plain)))?
        .ok_or_else(|| Error::new("field encryption is off (no entity-facade@crypt-pass)"))
}

/// A value as the audit log keeps it. Java writes `toString()`, so a date is text, not a number: a timestamp is ISO 8601
/// in UTC with milliseconds (`2026-01-02T15:04:05.000Z`, which names its zone where Java's does not), a date
/// `2026-01-02` and a time `15:04:05`. A list, which only a key of a json field has, is its JSON text. Anything else is
/// its plain text.
pub(crate) fn audit_value_text(value: &Value) -> String {
    match value {
        Value::Timestamp(timestamp) => timestamp.strftime("%Y-%m-%dT%H:%M:%S%.3fZ").to_string(),
        Value::Date(date) => date.strftime("%Y-%m-%d").to_string(),
        Value::Time(time) => time.strftime("%H:%M:%S").to_string(),
        Value::List(_) => moqui_lib::json::to_json(value).to_string(),
        other => to_plain_string(other),
    }
}

fn clip_text(text: &str) -> String {
    if text.chars().nth(TEXT_LIMIT).is_none() {
        return text.to_string();
    }
    text.chars().take(TEXT_LIMIT).collect()
}

fn audit_stack() -> String {
    let names = (crate::hooks::get().stack_names)();
    // Java length/substring count UTF-16 units. A split surrogate is represented lossily in a Rust string.
    String::from_utf16_lossy(&names.encode_utf16().take(TEXT_LIMIT).collect::<Vec<_>>())
}

#[allow(clippy::too_many_arguments)]
fn insert_audit(
    facade: &EntityFacade,
    entity: &EntityDefinition,
    field_name: &str,
    values: &FieldMap,
    change: &AuditChange<'_>,
    audit_id: Option<String>,
    new_text: Option<String>,
    old_text: Option<String>,
) -> Result<(), Error> {
    let mut row = BTreeMap::new();
    if let Some(audit_id) = &audit_id {
        row.insert("auditHistorySeqId".to_string(), Value::string(audit_id));
    }
    row.insert(
        "changedEntityName".to_string(),
        Value::string(entity.full_name.as_str()),
    );
    row.insert("changedFieldName".to_string(), Value::string(field_name));
    row.insert("changedDate".to_string(), change.date.clone());
    row.insert("changeOperation".to_string(), Value::string(change.operation));
    if let Some(change_id) = &change.id {
        row.insert("changeId".to_string(), Value::string(change_id));
    }
    row.insert(AUDIT_TRANSACTION.to_string(), Value::string(&change.transaction_id));
    row.insert("artifactStack".to_string(), Value::string(audit_stack()));
    // Java stamps the acting user and visit on each audit row.
    if let Some(user_id) = (crate::hooks::get().user_id)().filter(|id| !id.is_empty()) {
        row.insert("changedByUserId".to_string(), Value::string(user_id));
    }
    if let Some(visit_id) = (crate::hooks::get().visit_id)().filter(|id| !id.is_empty()) {
        row.insert("changedInVisitId".to_string(), Value::string(visit_id));
    }
    if let Some(text) = new_text {
        row.insert("newValueText".to_string(), Value::string(text));
    }
    if let Some(text) = old_text {
        row.insert("oldValueText".to_string(), Value::string(text));
    }
    // As Java: a `{field}_changeReason` in the context.
    if let Some(reason) = (crate::hooks::get().context_value)(&format!("{field_name}_changeReason"))
        .map(|value| moqui_lib::object::to_plain_string(&value))
        .filter(|reason| !reason.is_empty())
    {
        row.insert("changeReason".to_string(), Value::string(reason));
    }
    put_pk(&mut row, entity, values);
    if let Some((subject, group)) = &change.identity.grant {
        // Keep organization joins and group filters independent of current membership.
        row.insert("pkSecondaryValue".to_string(), Value::string(subject));
        row.insert("pkRestCombinedValue".to_string(), Value::string(group));
    }
    row.insert("originalKeyJson".to_string(), Value::string(&change.identity.original));
    if let Some(text) = &change.identity.business {
        row.insert("businessIdentityJson".to_string(), Value::string(text));
    }
    // As Java, through `create#moqui.entity.EntityAuditLog` with authorization off, so its service ECA rules run. With
    // no context entered, or one whose services write through another facade, the row is created directly.
    let same_facade = (crate::hooks::get().current_facade)()
        .is_some_and(|current| std::sync::Arc::ptr_eq(&current.inner, &facade.inner));
    if same_facade {
        crate::hooks::call(&format!("create#{AUDIT_ENTITY}"), &row, true)?;
        return Ok(());
    }
    let mut value = facade.make_value(AUDIT_ENTITY)?;
    if audit_id.is_none() {
        value.set_sequenced_id_primary(facade)?;
    }
    for (name, field_value) in row {
        value.set(name, field_value);
    }
    value.create(facade)
}

fn put_pk(row: &mut BTreeMap<String, Value>, entity: &EntityDefinition, values: &FieldMap) {
    let names = entity.pk_field_names();
    if let Some(name) = names.first() {
        if let Some(text) = plain_text(values.get(*name)) {
            row.insert("pkPrimaryValue".to_string(), Value::string(text));
        }
    }
    if let Some(name) = names.get(1) {
        if let Some(text) = plain_text(values.get(*name)) {
            row.insert("pkSecondaryValue".to_string(), Value::string(text));
        }
    }
    if names.len() <= 2 {
        return;
    }
    let mut combined = String::new();
    for (index, name) in names.iter().skip(2).enumerate() {
        if index > 0 {
            combined.push(',');
        }
        let text = plain_text(values.get(*name)).unwrap_or_else(|| "null".to_string());
        combined.push_str(name);
        combined.push_str(":'");
        combined.push_str(&text);
        combined.push('\'');
    }
    if !combined.is_empty() {
        row.insert("pkRestCombinedValue".to_string(), Value::string(combined));
    }
}

fn plain_text(value: Option<&Value>) -> Option<String> {
    present(value).map(to_plain_string)
}

/// Java's audit log stamps `ec.user.nowTimestamp`, so it follows the effective time.
fn changed_now() -> Value {
    crate::hooks::now_effective_value()
}

/// The localized fields of a find's entity, worked out once per find and shared by each value it returns, and a view's
/// `pq-expression` aliases, which a value also reads in place of a stored field.
#[derive(Debug)]
pub(crate) struct L10nTargets {
    targets: Vec<LocalTarget>,
    pq_aliases: Vec<PqAlias>,
    /// The view's fields a `pq-expression` does not see: encrypted ones and `UserAccount` password material, by where
    /// each alias reads from ([`expression_hidden`]).
    pq_hidden: Vec<String>,
}

impl L10nTargets {
    pub(crate) fn has(&self, column: &str) -> bool {
        self.targets.iter().any(|target| target.column == column)
    }

    /// The expression of the `pq-expression` alias `name`.
    pub(crate) fn pq_expression(&self, name: &str) -> Option<&str> {
        self.pq_aliases
            .iter()
            .find(|alias| alias.name == name)
            .map(|alias| alias.expression.as_str())
    }

    /// Whether a `pq-expression` is evaluated without the stored field `name`.
    pub(crate) fn pq_hides(&self, name: &str) -> bool {
        self.pq_hidden.iter().any(|hidden| hidden == name)
    }

    pub(crate) fn pq_names(&self) -> impl Iterator<Item = &str> {
        self.pq_aliases.iter().map(|alias| alias.name.as_str())
    }

    pub(crate) fn columns(&self) -> impl Iterator<Item = &str> {
        self.targets.iter().map(|target| target.column.as_str())
    }

    /// The columns the lookup of `column` reads: itself and its record's primary key.
    pub(crate) fn read_columns<'a>(&'a self, column: &'a str) -> impl Iterator<Item = &'a str> {
        let pk = self
            .targets
            .iter()
            .find(|target| target.column == column)
            .and_then(|target| target.pk_column.as_deref());
        std::iter::once(column).chain(pk)
    }
}

#[derive(Debug)]
struct LocalTarget {
    entity_name: String,
    field_name: String,
    column: String,
    /// The column of the record's single primary key field; `None` when it has more than one.
    pk_column: Option<String>,
}

/// The localized fields and `pq-expression` aliases of `entity`, or `None` when it has none or this is a raw read (an
/// internal read that must see what is stored). A lookup that fails is logged and the values stay as stored.
pub(crate) fn l10n_targets(facade: &EntityFacade, entity: &EntityDefinition) -> Option<std::sync::Arc<L10nTargets>> {
    if raw_read() {
        return None;
    }
    let targets = if entity.is_view {
        match view_targets_for(facade, entity) {
            Ok(targets) => targets,
            Err(err) => {
                tracing::error!(error = %err, "Could not find the localized fields of {}, not localizing", entity.full_name);
                Vec::new()
            }
        }
    } else {
        plain_targets(entity)
    };
    let pq_aliases = entity.pq_aliases.clone();
    let pq_hidden = if pq_aliases.is_empty() {
        Vec::new()
    } else {
        expression_hidden_for(facade, entity)
    };
    (!targets.is_empty() || !pq_aliases.is_empty()).then(|| {
        std::sync::Arc::new(L10nTargets {
            targets,
            pq_aliases,
            pq_hidden,
        })
    })
}

/// The fields of the view `entity` its `pq-expression` aliases are evaluated without (see [`expression_hidden`]). When
/// the members cannot be read, every field is left out: an expression then reads nulls, never a secret.
fn expression_hidden_for(facade: &EntityFacade, entity: &EntityDefinition) -> Vec<String> {
    let anchor = entity
        .member_entities
        .first()
        .map_or(entity.full_name.as_str(), |member| member.entity_name.as_str());
    facade
        .with_entity(anchor, |_, _, model| Ok(expression_hidden(entity, model)))
        .unwrap_or_else(|err| {
            tracing::error!(error = %err, "Could not read the members of {}; its expressions see no fields", entity.full_name);
            entity
                .aliases
                .iter()
                .map(|alias| alias.name.clone())
                .chain(entity.fields.iter().map(|field| field.name.clone()))
                .collect()
        })
}

/// A view's fields that are encrypted or are `UserAccount` password material, followed through the alias to the field
/// it reads (a member that is itself a view included), so a renamed alias is still found. An alias whose origin cannot
/// be followed is left out too.
pub(crate) fn expression_hidden(view: &EntityDefinition, model: &EntityModel) -> Vec<String> {
    let mut hidden: Vec<String> = view
        .fields
        .iter()
        .filter(|field| {
            field.encrypt
                || (super::sensitive::is_user_account_entity(&view.full_name)
                    && super::sensitive::USER_ACCOUNT_SECRET_FIELDS.contains(&field.name.as_str()))
        })
        .map(|field| field.name.clone())
        .collect();
    for alias in &view.aliases {
        if alias.encrypt || alias_is_secret(view, alias, model, 0) {
            hidden.push(alias.name.clone());
        }
    }
    hidden
}

fn alias_is_secret(
    view: &EntityDefinition,
    alias: &moqui_db::model::FieldAlias,
    model: &EntityModel,
    depth: usize,
) -> bool {
    let Some(entity_alias) = alias.entity_alias.as_deref() else {
        // an expression or a complex alias reads no one field
        return false;
    };
    let Some(member_name) = member_entity_name(view, entity_alias) else {
        return true;
    };
    let Ok(member) = model.entity(&member_name) else {
        return true;
    };
    let field_name = alias.field.as_deref().unwrap_or(&alias.name);
    if member.is_view {
        return match member.alias(field_name) {
            Some(inner) if depth < 8 => inner.encrypt || alias_is_secret(member, inner, model, depth + 1),
            _ => true,
        };
    }
    member.field(field_name).is_some_and(|field| field.encrypt)
        || (super::sensitive::is_user_account_entity(&member.full_name)
            && super::sensitive::USER_ACCOUNT_SECRET_FIELDS.contains(&field_name))
}

/// The user's locale, as Java's `userFacade.getLocale()`; the facade's own with no execution context.
pub(crate) fn current_locale(facade: &EntityFacade) -> String {
    if crate::hooks::entered() {
        (crate::hooks::get().locale)()
    } else {
        facade.locale()
    }
}

/// The localized value of `column` in `locale`, or `None` to use the stored value: the column is not localized, there
/// is no localization, or the lookup failed (logged; the read itself still succeeds).
pub(crate) fn localize_field(
    facade: &EntityFacade,
    targets: &L10nTargets,
    values: &FieldMap,
    column: &str,
    locale: &str,
) -> Option<Value> {
    let lookup = match localize_lookup(facade, targets, values, column, locale) {
        Ok(lookup) => lookup,
        Err(known) => return known,
    };
    let LocalizeLookup {
        target,
        pk,
        stored,
        memo,
    } = lookup;
    if let Some((key, generation)) = &memo {
        if let Some(found) = facade.with_slot_read(LocalizedMemo::default, |memo| memo.get(key, *generation)) {
            return found;
        }
    }
    match find_localized(facade, target, &pk, stored.as_deref(), &locale_chain(locale)) {
        Ok(found) => {
            if let Some((key, generation)) = memo {
                facade.with_slot_read(LocalizedMemo::default, |memo| memo.put(key, generation, found.clone()));
            }
            found
        }
        Err(err) => {
            tracing::error!(
                error = %err,
                "Could not localize field {} of {} {pk}, using the stored value",
                target.field_name,
                target.entity_name
            );
            None
        }
    }
}

/// [`localize_field`] when it needs no find: the answer is known without a lookup, or the facade's memo holds it.
/// `None` when the find is needed. It runs no find and no script, so a script engine need not be lent for it.
pub(crate) fn localize_memoized(
    facade: &EntityFacade,
    targets: &L10nTargets,
    values: &FieldMap,
    column: &str,
    locale: &str,
) -> Option<Option<Value>> {
    let lookup = match localize_lookup(facade, targets, values, column, locale) {
        Ok(lookup) => lookup,
        Err(known) => return Some(known),
    };
    let (key, generation) = lookup.memo.as_ref()?;
    facade.with_slot_read(LocalizedMemo::default, |memo| memo.get(key, *generation))
}

/// What [`localize_field`] finds with: the target, the record's key and stored text, and the memo's key and
/// generation (none in a simulation).
struct LocalizeLookup<'a> {
    target: &'a LocalTarget,
    pk: String,
    stored: Option<String>,
    memo: Option<(String, u64)>,
}

/// The lookup [`localize_field`] makes, or its answer when it needs none (`Err`): the column is not localized, there
/// is no locale, or the record has neither a key nor a stored text.
fn localize_lookup<'a>(
    facade: &EntityFacade,
    targets: &'a L10nTargets,
    values: &FieldMap,
    column: &str,
    locale: &str,
) -> Result<LocalizeLookup<'a>, Option<Value>> {
    let Some(target) = targets.targets.iter().find(|target| target.column == column) else {
        return Err(None);
    };
    if locale.is_empty() {
        return Err(None);
    }
    let pk = target
        .pk_column
        .as_ref()
        .and_then(|column| pk_text(values.get(column.as_str())));
    let stored = plain_text(values.get(target.column.as_str())).filter(|text| !text.is_empty());
    if pk.is_none() && stored.is_none() {
        return Err(None);
    }
    let pk = pk.unwrap_or_default();
    let memo = (!super::cache::sim_entered()).then(|| {
        let key = format!(
            "{}\u{0}{}\u{0}{pk}\u{0}{}\u{0}{locale}",
            target.entity_name,
            target.field_name,
            stored.as_deref().unwrap_or("\u{1}")
        );
        (key, super::cache::localized_generation(facade))
    });
    Ok(LocalizeLookup {
        target,
        pk,
        stored,
        memo,
    })
}

/// The localized value of each field read, by entity, field, primary key, stored text and locale, kept with the facade
/// until a write to `LocalizedEntityField` or `LocalizedMessage` ([`super::cache::localized_generation`]). A field that
/// has no localization is the common case and cost up to six cached finds a read; Java's `l10n.message` cache keeps the
/// message lookups the same way.
#[derive(Default)]
struct LocalizedMemo {
    entries: std::sync::Mutex<(u64, std::collections::HashMap<String, Option<Value>>)>,
}

/// The entries a memo keeps before it starts again.
const MAX_LOCALIZED_MEMO: usize = 10_000;

impl LocalizedMemo {
    fn get(&self, key: &str, generation: u64) -> Option<Option<Value>> {
        let entries = moqui_lib::sync::lock(&self.entries);
        if entries.0 != generation {
            return None;
        }
        entries.1.get(key).cloned()
    }

    fn put(&self, key: String, generation: u64, found: Option<Value>) {
        let mut entries = moqui_lib::sync::lock(&self.entries);
        if entries.0 != generation {
            // A write since the lookup began: what it found may be stale, and older entries are.
            if generation < entries.0 {
                return;
            }
            *entries = (generation, std::collections::HashMap::new());
        }
        if entries.1.len() >= MAX_LOCALIZED_MEMO {
            entries.1.clear();
        }
        entries.1.insert(key, found);
    }
}

fn plain_targets(entity: &EntityDefinition) -> Vec<LocalTarget> {
    let pk_column = match entity.pk_field_names().as_slice() {
        [pk] => Some(pk.to_string()),
        _ => None,
    };
    entity
        .fields
        .iter()
        .filter(|field| field.enable_localization)
        .map(|field| LocalTarget {
            entity_name: entity.full_name.clone(),
            field_name: field.name.clone(),
            column: field.name.clone(),
            pk_column: pk_column.clone(),
        })
        .collect()
}

/// A dynamic view is not in the model. Use a member entity to reach the model, and keep `view` as given.
fn view_targets_for(facade: &EntityFacade, view: &EntityDefinition) -> Result<Vec<LocalTarget>, Error> {
    let anchor = view
        .member_entities
        .first()
        .map(|member| member.entity_name.as_str())
        .unwrap_or(view.full_name.as_str());
    match facade.with_entity(anchor, |_, _, model| view_targets(view, model)) {
        Ok(targets) => Ok(targets),
        Err(_) if anchor == view.full_name => Ok(Vec::new()),
        Err(err) => Err(err),
    }
}

fn view_targets(view: &EntityDefinition, model: &EntityModel) -> Result<Vec<LocalTarget>, Error> {
    let mut targets = Vec::new();
    let mut seen = HashSet::new();
    for alias in &view.aliases {
        if alias.function.is_some() {
            continue;
        }
        let Some(entity_alias) = alias.entity_alias.as_deref() else {
            continue;
        };
        let Some(member_name) = member_entity_name(view, entity_alias) else {
            continue;
        };
        let member = model.entity(&member_name)?;
        let field_name = alias.field.clone().unwrap_or_else(|| alias.name.clone());
        if !member.field(&field_name).is_some_and(|field| field.enable_localization) {
            continue;
        }
        let pk_column = member_pk_column(view, member, entity_alias);
        push_target(
            &mut targets,
            &mut seen,
            LocalTarget {
                entity_name: member.full_name.clone(),
                field_name,
                column: alias.name.clone(),
                pk_column,
            },
        );
    }
    Ok(targets)
}

fn push_target(targets: &mut Vec<LocalTarget>, seen: &mut HashSet<String>, target: LocalTarget) {
    if seen.insert(target.column.clone()) {
        targets.push(target);
    }
}

fn member_entity_name(view: &EntityDefinition, alias: &str) -> Option<String> {
    view.member(alias).map(|member| member.entity_name.clone())
}

fn member_pk_column(view: &EntityDefinition, member: &EntityDefinition, entity_alias: &str) -> Option<String> {
    let pk = match member.pk_field_names().as_slice() {
        [pk] => pk.to_string(),
        _ => return None,
    };
    for alias in &view.aliases {
        if alias.function.is_some() || alias.entity_alias.as_deref() != Some(entity_alias) {
            continue;
        }
        let source = alias.field.as_deref().unwrap_or(alias.name.as_str());
        if source == pk {
            return Some(alias.name.clone());
        }
    }
    None
}

fn pk_text(value: Option<&Value>) -> Option<String> {
    let text = plain_text(value)?;
    if text.is_empty() {
        None
    } else {
        Some(text)
    }
}

/// Full locale, then drop the region, then the language, then `default`, as Java's localized field get.
fn locale_chain(locale: &str) -> Vec<String> {
    let mut chain = Vec::new();
    push_locale(&mut chain, locale);
    let normalized = locale.replace('-', "_");
    push_locale(&mut chain, &normalized);
    let mut current = normalized;
    while let Some((head, _)) = current.rsplit_once('_') {
        if head.is_empty() {
            break;
        }
        push_locale(&mut chain, head);
        current = head.to_string();
    }
    if !chain.is_empty() {
        push_locale(&mut chain, "default");
    }
    chain
}

fn push_locale(chain: &mut Vec<String>, locale: &str) {
    if locale.is_empty() || chain.iter().any(|item| item == locale) {
        return;
    }
    chain.push(locale.to_string());
}

/// Java's localized field get: the `LocalizedEntityField` for the record (single primary key only) in each locale of
/// the chain, else the `LocalizedMessage` for the stored text in each locale. Both read through the entity cache.
fn find_localized(
    facade: &EntityFacade,
    target: &LocalTarget,
    pk: &str,
    stored: Option<&str>,
    locales: &[String],
) -> Result<Option<Value>, Error> {
    if !pk.is_empty() {
        for locale in locales {
            let row = facade
                .find(LOCALIZED_ENTITY)?
                .eq("entityName", Value::string(target.entity_name.as_str()))
                .eq("fieldName", Value::string(target.field_name.as_str()))
                .eq("pkValue", Value::string(pk))
                .eq("locale", Value::string(locale.as_str()))
                .use_cache(true)
                .one()?;
            if let Some(row) = row {
                return Ok(Some(row.get("localized").cloned().unwrap_or(Value::Null)));
            }
        }
    }
    let Some(original) = stored else {
        return Ok(None);
    };
    for locale in locales {
        let row = facade
            .find(LOCALIZED_MESSAGE)?
            .eq("original", Value::string(original))
            .eq("locale", Value::string(locale.as_str()))
            .use_cache(true)
            .one()?;
        if let Some(row) = row {
            return Ok(Some(row.get("localized").cloned().unwrap_or(Value::Null)));
        }
    }
    Ok(None)
}

#[cfg(test)]
#[path = "field_rw_tests.rs"]
mod tests;
