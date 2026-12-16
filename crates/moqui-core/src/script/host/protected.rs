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

//! Trusted business scripts check access to the relying action. Resolve the persisted use against
//! that action's exact identity before touching its bytes. A blob digest is never a read capability.
//! A read also finds the relying record under the caller's authorization (its artifact authorization and entity filters),
//! so a script that forgot its own check reads no evidence of a record its user may not read. A service that checked its
//! caller and disabled authorization reads as itself, as its own finds do; the record's domain rule stays the domain's.
use super::{entity_facade, method, Call, HostError, Method, Ret};
use crate::resource::protected::{self, Evidence, Reliance};
use moqui_lib::object::Value;

pub(super) static METHODS: &[Method] = &[
    method!("tools", "digestBytes", [Value], None, leaf, digest_bytes),
    method!("tools", "protectContent", [Value, Value], protect),
    method!("tools", "readProtectedContent", [Text, Value], read),
    method!("tools", "readObservedContent", [Text, Value], read_observed),
    method!("tools", "releaseProtectedContent", [Text, Value], release),
];

fn bytes<'a>(call: &'a Call<'_>) -> Result<&'a [u8], HostError> {
    match call.value(0) {
        Some(Value::Bytes(data)) => Ok(data),
        _ => Err(HostError::message("Expected binary content")),
    }
}
fn digest_bytes(call: &mut Call<'_>) -> Result<Ret, HostError> {
    Ok(crate::resource::blob::blob_id(bytes(call)?).into())
}
fn relying(call: &Call<'_>) -> Result<Reliance, HostError> {
    let Some(Value::Map(m)) = call.value(1) else {
        return Err(HostError::message("Expected protected content use"));
    };
    let text = |name: &str| {
        m.get(name)
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .ok_or_else(|| HostError::message(format!("Expected {name} for protected content")))
    };
    let retain_until = match m.get("retainUntilDate") {
        None | Some(Value::Null) => None,
        Some(Value::Timestamp(t)) => Some(*t),
        _ => return Err(HostError::message("Expected a retention timestamp")),
    };
    Ok(Reliance {
        record_entity_name: text("recordEntityName")?,
        record_id: text("recordId")?,
        purpose: text("purpose")?,
        audience: text("audience")?,
        retain_until,
    })
}

fn matches_use(expected: &Reliance, actual: &Reliance) -> bool {
    actual.record_entity_name == expected.record_entity_name
        && actual.record_id == expected.record_id
        && actual.purpose == expected.purpose
        && actual.audience == expected.audience
}

/// Whether the relying record of a use is there and readable under the caller's authorization: an entity of one primary key
/// field, found by `recordId` with the authorization and entity filters in effect (none when the caller disabled them).
fn record_readable(facade: &crate::entity::EntityFacade, reliance: &Reliance) -> Result<bool, moqui_lib::error::Error> {
    let pks = crate::entity::cache::pk_field_names(facade, &reliance.record_entity_name)?;
    let [pk] = &pks[..] else {
        return Ok(false);
    };
    Ok(facade
        .find(&reliance.record_entity_name)?
        .eq(pk, Value::string(&reliance.record_id))
        .use_cache(false)
        .one()?
        .is_some())
}

/// The check of a read: the use the script names, and its relying record readable by the caller.
fn readable(
    facade: &crate::entity::EntityFacade,
    expected: &Reliance,
    actual: &Reliance,
) -> Result<bool, moqui_lib::error::Error> {
    Ok(matches_use(expected, actual) && record_readable(facade, actual)?)
}

fn protect(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let facade = entity_facade()?;
    if facade.sim_active() {
        return Err(HostError::message("Simulation cannot publish protected content"));
    }
    let reliance = relying(call)?;
    let version = protected::protect(&facade, &reliance, Evidence::Current(bytes(call)?), |_, r| {
        Ok(matches_use(&reliance, r))
    })
    .map_err(HostError::Lib)?;
    let digest = version
        .sha256
        .ok_or_else(|| HostError::message("Missing protected digest"))?;
    Ok(Value::Map(
        [
            ("contentUseId".into(), Value::string(version.use_id)),
            ("contentHash".into(), Value::string(digest)),
        ]
        .into_iter()
        .collect(),
    )
    .into())
}

fn read(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let reliance = relying(call)?;
    let facade = entity_facade()?;
    let data = protected::read_verified(&facade, &call.text_or_empty(0), |_, r| readable(&facade, &reliance, r))
        .map_err(HostError::Lib)?;
    Ok(Value::Bytes(data).into())
}

fn read_observed(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let reliance = relying(call)?;
    let facade = entity_facade()?;
    let data = protected::read_observed(&facade, &call.text_or_empty(0), |_, r| readable(&facade, &reliance, r))
        .map_err(HostError::Lib)?;
    Ok(Value::Bytes(data).into())
}

fn release(call: &mut Call<'_>) -> Result<Ret, HostError> {
    let reliance = relying(call)?;
    let facade = entity_facade()?;
    if facade.sim_active() {
        return Err(HostError::message("Simulation cannot release protected content"));
    }
    protected::release(&facade, &call.text_or_empty(0), |_, r| Ok(matches_use(&reliance, r)))
        .map_err(HostError::Lib)?;
    Ok(Ret::Undefined)
}
