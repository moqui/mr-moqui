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

//! The key a record is watched by: 64 bits of SipHash over the entity's full name and its primary key values. The values
//! themselves are not kept, so two records with one key cost a check that finds nothing and never a change missed. The
//! hash key is one for the cluster ([`HashKey`]), so members name a record to each other by it.
//!
//! Both sides give the values in one form (the field's Java type, a time stamp with the digits its column keeps, a
//! decimal without trailing zeros), so a key as written and the same key read back are one.

use std::hash::Hasher;
use std::sync::Arc;

use moqui_db::dialect::Dialect;
use moqui_db::model::{EntityDefinition, EntityModel};
use moqui_lib::object::{basic_convert_text, is_java_type, to_plain_string, Value};
use sha2::{Digest, Sha256};
use siphasher::sip::SipHasher13;

use super::super::cache::stored_timestamp;
use super::super::value::FieldMap;

/// After the name and after each value, so ("a", "bc") and ("ab", "c") are two keys.
const END: u8 = 0xff;

/// The secret the record keys are hashed with.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct HashKey([u8; 16]);

impl HashKey {
    /// One of this process alone. None when the system has no random bytes to give.
    pub(super) fn random() -> Option<Self> {
        let mut bytes = [0u8; 16];
        match getrandom::fill(&mut bytes) {
            Ok(()) => Some(Self(bytes)),
            Err(err) => {
                tracing::error!("Entity Watch is off: could not read random bytes: {err}");
                None
            }
        }
    }

    /// The one every holder of `secret` works out.
    #[must_use]
    pub fn of_secret(secret: &[u8]) -> Self {
        let digest = Sha256::new()
            .chain_update(b"moqui entity watch record key\0")
            .chain_update(secret)
            .finalize();
        let mut bytes = [0u8; 16];
        bytes.copy_from_slice(&digest[..16]);
        Self(bytes)
    }
}

impl HashKey {
    pub(super) fn bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl std::fmt::Debug for HashKey {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        out.write_str("HashKey")
    }
}

/// How the key of one entity's records is made.
#[derive(Clone)]
pub(crate) struct KeyMaker {
    /// The hash with the entity's name in it.
    start: SipHasher13,
    /// The primary key fields, each with its Java type.
    fields: Vec<(Arc<str>, String)>,
    /// The digits of a second a time stamp column keeps, and whether the database is Postgres.
    stamps: Option<(u8, bool)>,
}

impl KeyMaker {
    /// None for an entity with no primary key.
    pub(crate) fn new(key: HashKey, entity: &EntityDefinition, dialect: &Dialect, model: &EntityModel) -> Option<Self> {
        let names = entity.pk_field_names();
        if names.is_empty() {
            return None;
        }
        let fields = names
            .into_iter()
            .map(|name| {
                let java = entity
                    .fields
                    .iter()
                    .find(|field| field.name == name)
                    .and_then(|field| super::super::params::java_of(model, field))
                    .unwrap_or_default();
                (Arc::from(name), java)
            })
            .collect();
        let mut start = SipHasher13::new_with_key(&key.0);
        start.write(entity.full_name.as_bytes());
        start.write_u8(END);
        Some(Self {
            start,
            fields,
            stamps: dialect
                .timestamp_digits()
                .map(|digits| (digits, dialect.name.starts_with("postgres"))),
        })
    }

    /// The names of the primary key's fields.
    pub(crate) fn names(&self) -> impl ExactSizeIterator<Item = &Arc<str>> {
        self.fields.iter().map(|(name, _)| name)
    }

    /// The key of the record whose key values are in `values` under their own names; none when one is missing.
    pub(crate) fn key(&self, values: &FieldMap) -> Option<u64> {
        self.key_by(|name| values.get(name))
    }

    /// The key of the record with the value `find` gives for each key field.
    pub(crate) fn key_by<'a>(&self, find: impl Fn(&str) -> Option<&'a Value>) -> Option<u64> {
        let mut hasher = self.start;
        for (name, java) in &self.fields {
            let value = find(name).filter(|value| !value.is_null())?;
            if is_java_type(value, java) {
                self.feed(&mut hasher, value);
            } else {
                self.feed(&mut hasher, &basic_convert_text(value, java).value);
            }
        }
        Some(hasher.finish())
    }

    /// The record's id as a screen and a service name it: the key value of a one field key; the values of a longer one
    /// with a comma between.
    pub(crate) fn id_text(&self, values: &FieldMap) -> String {
        let texts: Vec<String> = self
            .fields
            .iter()
            .filter_map(|(name, _)| values.get(name).map(to_plain_string))
            .collect();
        texts.join(",")
    }

    fn feed(&self, hasher: &mut SipHasher13, value: &Value) {
        match value {
            Value::String(text) => hasher.write(text.as_bytes()),
            Value::I32(number) => hasher.write(&i64::from(*number).to_le_bytes()),
            Value::I64(number) => hasher.write(&number.to_le_bytes()),
            Value::Decimal(number) => hasher.write(number.normalize().to_string().as_bytes()),
            Value::Timestamp(stamp) => {
                let stamp = match self.stamps {
                    Some((digits, postgres)) => stored_timestamp(*stamp, digits, postgres),
                    None => *stamp,
                };
                hasher.write(&stamp.as_nanosecond().to_le_bytes());
            }
            other => hasher.write(to_plain_string(other).as_bytes()),
        }
        hasher.write_u8(END);
    }
}
