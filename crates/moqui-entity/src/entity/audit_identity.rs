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

//! Identity carried by a write's audit rows (plans/archive/Data-Model-Review.md, F6). A historical key must be
//! interpretable even if the entity has since been renamed, given a new key, or deleted altogether.

use std::collections::BTreeMap;

use moqui_db::model::EntityDefinition;
use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};
use serde::{Deserialize, Serialize};

use super::FieldMap;

/// An original key captured by the writer or preserved by a migration. Never infer old field names from
/// the current model. Even the first two positions of a manually written audit row may be business values.
#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "format", deny_unknown_fields)]
pub enum OriginalKey {
    #[serde(rename = "named-v1")]
    Named {
        entity: String,
        fields: BTreeMap<String, String>,
    },
    #[serde(rename = "positional-v1")]
    Positional {
        entity: String,
        primary: Option<String>,
        secondary: Option<String>,
        // This legacy text does not escape quotes or delimiters. Leave it intact.
        rest: Option<String>,
    },
}

/// A named identity value is plain key text, including epoch milliseconds for a timestamp.
/// Distinguish an absent identity on older rows from a known null in an optional field.
#[derive(Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(tag = "format", deny_unknown_fields)]
pub enum BusinessIdentity {
    #[serde(rename = "business-v1")]
    Named { fields: BTreeMap<String, Option<String>> },
}

fn json(value: &impl Serialize) -> Result<String, Error> {
    serde_json::to_string(value).map_err(|err| Error::new(format!("cannot encode audit identity: {err}")))
}

fn read<T: serde::de::DeserializeOwned>(row: &FieldMap, column: &str) -> Result<Option<T>, Error> {
    let Some(value) = row.get(column).filter(|value| !value.is_null()) else {
        return Ok(None);
    };
    value
        .as_str()
        .and_then(|text| serde_json::from_str(text).ok())
        .map(Some)
        .ok_or_else(|| Error::new(format!("invalid audit {column}")))
}

/// Return exactly the identity that was logged, independent of the current entity's key order.
pub fn original_key(row: &FieldMap) -> Result<OriginalKey, Error> {
    if let Some(key) = read(row, "originalKeyJson")? {
        return Ok(key);
    }
    let text = |name: &str| row.get(name).filter(|v| !v.is_null()).map(to_plain_string);
    Ok(OriginalKey::Positional {
        entity: text("changedEntityName").ok_or_else(|| Error::new("audit row lacks changedEntityName"))?,
        primary: text("pkPrimaryValue"),
        secondary: text("pkSecondaryValue"),
        rest: text("pkRestCombinedValue"),
    })
}

/// Read the business columns captured with this change. Never resolve them from a current row.
pub fn business_identity(row: &FieldMap) -> Result<Option<BusinessIdentity>, Error> {
    read(row, "businessIdentityJson")
}

/// Capture a source audit row before translating its entity name or key. The first identity wins on reimport.
pub fn original_key_json(row: &FieldMap) -> Result<String, Error> {
    json(&original_key(row)?)
}

/// Preserve the source identity in a row that will be translated in place.
pub fn preserve_original_key(row: &mut FieldMap) -> Result<(), Error> {
    let encoded = original_key_json(row)?;
    row.insert("originalKeyJson".into(), Value::string(encoded));
    Ok(())
}

/// Encoded once for all the field rows of one change.
pub(super) struct Identity {
    pub original: String,
    pub business: Option<String>,
    /// Indexed grantee and group for scoped reporting without the current period row.
    pub grant: Option<(String, String)>,
}

pub(super) fn capture(
    entity: &EntityDefinition,
    values: &FieldMap,
    stored: &FieldMap,
    delete: bool,
) -> Result<Identity, Error> {
    let mut keys = BTreeMap::new();
    let mut fields = BTreeMap::new();
    for field in entity.fields.iter().filter(|field| field.is_pk || field.audit_identity) {
        if field.encrypt {
            return Err(Error::new(format!(
                "encrypted audit identity {}.{}",
                entity.full_name, field.name
            )));
        }
        let name = field.name.as_str();
        if field.is_pk {
            let value = values
                .get(name)
                .filter(|v| !v.is_null())
                .ok_or_else(|| Error::new(format!("missing audit key {}.{name}", entity.full_name)))?;
            keys.insert(field.name.clone(), to_plain_string(value));
        }
        if field.audit_identity {
            // A key-only delete has no side values. Ignore any untrusted values supplied with it.
            let value = if delete {
                stored.get(name)
            } else {
                values.get(name).or_else(|| stored.get(name))
            };
            fields.insert(field.name.clone(), value.filter(|v| !v.is_null()).map(to_plain_string));
        }
    }
    let original = json(&OriginalKey::Named {
        entity: entity.full_name.clone(),
        fields: keys,
    })?;
    let subject = match entity.full_name.as_str() {
        "moqui.security.UserGroupMember" if entity.field("userGroupMemberId").is_some_and(|f| f.is_pk) => {
            Some("userId")
        }
        "moqui.security.UserGroupPermission" if entity.field("userGroupPermissionId").is_some_and(|f| f.is_pk) => {
            Some("userPermissionId")
        }
        _ => None,
    };
    let grant = subject.and_then(|name| Some((fields.get(name)?.clone()?, fields.get("userGroupId")?.clone()?)));
    let business = if fields.is_empty() {
        None
    } else {
        Some(json(&BusinessIdentity::Named { fields })?)
    };
    Ok(Identity {
        original,
        business,
        grant,
    })
}

#[cfg(test)]
#[path = "audit_identity_tests.rs"]
mod tests;
