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

//! Preserve exactly the bytes a trusted action used, independently of a working file or its history.
//! The immutable version is a content blob, shared across uses. Every use has its own access and retention.

use jiff::Timestamp;
use moqui_lib::error::Error;
use moqui_lib::object::Value;

use super::blob::{blob_id, is_blob_id, BlobStore};
use crate::entity::{EntityFacade, EntityValue};

const USE: &str = "moqui.resource.ProtectedContentUse";

/// The action relying on this version. Resolve access through this record, never through the blob id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reliance {
    pub record_entity_name: String,
    pub record_id: String,
    pub purpose: String,
    pub audience: String,
    /// Earliest possible release. None means indefinite retention.
    pub retain_until: Option<Timestamp>,
}

/// The user's permission is checked independently for each operation on a use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Protect,
    Read,
    Release,
}

/// The bytes already read for the action, or an observation of imported evidence.
/// With no trustworthy prior digest an observation cannot attest what was originally issued.
pub enum Evidence<'a> {
    Current(&'a [u8]),
    Imported {
        bytes: Option<&'a [u8]>,
        original_sha256: Option<&'a str>,
        observed_at: Timestamp,
    },
}

/// What the action records in its own transaction. A missing version has no blob id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    pub use_id: String,
    pub sha256: Option<String>,
    pub verified: bool,
}

fn required(row: &EntityValue, name: &str) -> Result<String, Error> {
    match row.get(name) {
        Some(Value::String(value)) if !value.trim().is_empty() => Ok(value.to_string()),
        _ => Err(Error::new(format!("Missing {name} in {USE}"))),
    }
}

fn authorize(
    operation: Operation,
    reliance: &Reliance,
    allowed: impl FnOnce(Operation, &Reliance) -> Result<bool, Error>,
) -> Result<(), Error> {
    if !allowed(operation, reliance)? {
        return Err(Error::new("Access denied to protected content"));
    }
    Ok(())
}

/// Publish one immutable use in the action's transaction. BlobStore commits the bytes first.
/// If publication rolls back, ordinary collection can reclaim any unreferenced upload.
pub fn protect(
    facade: &EntityFacade,
    reliance: &Reliance,
    evidence: Evidence<'_>,
    allowed: impl FnOnce(Operation, &Reliance) -> Result<bool, Error>,
) -> Result<Version, Error> {
    if [
        &reliance.record_entity_name,
        &reliance.record_id,
        &reliance.purpose,
        &reliance.audience,
    ]
    .iter()
    .any(|value| value.trim().is_empty())
    {
        return Err(Error::new("A protected use needs a record, purpose and audience"));
    }
    authorize(Operation::Protect, reliance, allowed)?;
    let (bytes, original, observed) = match evidence {
        Evidence::Current(bytes) => (Some(bytes), None, None),
        Evidence::Imported {
            bytes,
            original_sha256,
            observed_at,
        } => (bytes, original_sha256, Some(observed_at)),
    };
    if original.is_some_and(|digest| !is_blob_id(digest)) {
        return Err(Error::new("Expected SHA-256 in lowercase hex"));
    }
    let store = BlobStore::new(facade.clone());
    let sha256 = bytes.map(|raw| store.put_bytes(raw).map(|blob| blob.id)).transpose()?;
    let verified = observed.is_none() || (original.is_some() && original == sha256.as_deref());
    let mut row = facade.make_value(USE)?;
    row.set_sequenced_id_primary(facade)?;
    let use_id = required(&row, "contentUseId")?;
    row.set("recordEntityName", Value::string(&reliance.record_entity_name));
    row.set("recordId", Value::string(&reliance.record_id));
    row.set("purpose", Value::string(&reliance.purpose));
    row.set("audience", Value::string(&reliance.audience));
    if let Some(until) = reliance.retain_until {
        row.set("retainUntilDate", Value::Timestamp(until));
    }
    if let Some(digest) = &sha256 {
        row.set("blobId", Value::string(digest));
    }
    if let Some(original) = original {
        row.set("originalHash", Value::string(original));
    }
    if let Some(observed) = observed {
        row.set("observedDate", Value::Timestamp(observed));
    }
    row.set("verified", Value::string(if verified { "Y" } else { "N" }));
    row.create(facade)?;
    Ok(Version {
        use_id,
        sha256,
        verified,
    })
}

fn resolve(
    facade: &EntityFacade,
    use_id: &str,
    operation: Operation,
    allowed: impl FnOnce(Operation, &Reliance) -> Result<bool, Error>,
) -> Result<EntityValue, Error> {
    let row = facade
        .find(USE)?
        .eq("contentUseId", Value::string(use_id))
        .use_cache(false)
        .one()?
        .ok_or_else(|| Error::new("Unknown protected content use"))?;
    let reliance = Reliance {
        record_entity_name: required(&row, "recordEntityName")?,
        record_id: required(&row, "recordId")?,
        purpose: required(&row, "purpose")?,
        audience: required(&row, "audience")?,
        retain_until: match row.get("retainUntilDate") {
            Some(Value::Timestamp(stamp)) => Some(*stamp),
            None | Some(Value::Null) => None,
            _ => return Err(Error::new("Invalid retention date")),
        },
    };
    authorize(operation, &reliance, allowed)?;
    if operation == Operation::Release && reliance.retain_until.is_none_or(|until| Timestamp::now() < until) {
        return Err(Error::new("Protected content is still under retention"));
    }
    Ok(row)
}

/// Verify the bytes again before returning them. No fallback to the current working file.
pub fn read_verified(
    facade: &EntityFacade,
    use_id: &str,
    allowed: impl FnOnce(Operation, &Reliance) -> Result<bool, Error>,
) -> Result<Vec<u8>, Error> {
    let row = resolve(facade, use_id, Operation::Read, allowed)?;
    let id = required(&row, "blobId")?;
    if required(&row, "verified")? != "Y" {
        return Err(Error::new("Unverified protected content cannot be reused"));
    }
    let bytes = BlobStore::new(facade.clone())
        .read(&id)?
        .ok_or_else(|| Error::new("Missing protected content"))?;
    if blob_id(&bytes) != id {
        return Err(Error::new("Protected content failed SHA-256 verification"));
    }
    Ok(bytes)
}

/// The bytes observed for an imported use, verified or not: for showing an imported file with its evidence status,
/// never for reusing it (a decision, copy or send reads [`read_verified`]). A use with no bytes (an absent original)
/// fails, as do bytes that no longer match the observed digest.
pub fn read_observed(
    facade: &EntityFacade,
    use_id: &str,
    allowed: impl FnOnce(Operation, &Reliance) -> Result<bool, Error>,
) -> Result<Vec<u8>, Error> {
    let row = resolve(facade, use_id, Operation::Read, allowed)?;
    let id = required(&row, "blobId")?;
    let bytes = BlobStore::new(facade.clone())
        .read(&id)?
        .ok_or_else(|| Error::new("Missing protected content"))?;
    if blob_id(&bytes) != id {
        return Err(Error::new("Protected content failed SHA-256 verification"));
    }
    Ok(bytes)
}

/// End only this use. Blob collection considers every remaining relationship before deleting any bytes.
pub fn release(
    facade: &EntityFacade,
    use_id: &str,
    allowed: impl FnOnce(Operation, &Reliance) -> Result<bool, Error>,
) -> Result<(), Error> {
    resolve(facade, use_id, Operation::Release, allowed)?.delete(facade)
}

#[cfg(test)]
mod tests;
