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

//! Cluster-wide fixed windows. Every reservation checks its limit and adds under the same row lock.
//! A window is chosen by the clock of the server that reserves (UTC hours and days), not the database's: with clock skew
//! between members, a reservation near a window's edge can land in the neighbouring window, so a limit can be passed
//! briefly there. The leases ([`crate::cluster::lock`]) use the database clock, as fencing needs; a limit does not.
//! Keep voice block lists, replay records and rolling histories separate from these counters.

use std::collections::BTreeMap;

use moqui_lib::error::Error;
use moqui_lib::object::{to_plain_string, Value};

use crate::context::ExecutionContext;
use crate::entity::{EntityFacade, EntityValue};
use crate::transaction::TransactionAttribute;
use crate::user::stamp_value;

pub const ENTITY: &str = "moqui.server.BucketCounter";
pub const DAY: i64 = 86_400_000;
pub const HOUR: i64 = 3_600_000;

pub struct Bucket<'a> {
    id: String,
    scope: &'a str,
    key: Option<&'a str>,
    start: i64,
    expire: i64,
}

impl<'a> Bucket<'a> {
    /// Scope and UTC window distinguish counters for the same key. Public identities arrive hashed
    /// together with their window number. SMS keys that contain phone numbers are hashed before storage.
    pub fn new(scope: &'a str, key: &'a str, when: i64, width: i64) -> Result<Self, Error> {
        if width <= 0 || when < 0 || key.is_empty() {
            return Err(Error::new("A bucket needs a key and a positive time window"));
        }
        let expected = match scope {
            "PublicAccount" => width,
            "GitReview" => HOUR,
            _ => DAY,
        };
        if width != expected {
            return Err(Error::new(format!("Invalid time window for {scope}")));
        }
        let start = when - when % width;
        let expire = width
            .checked_mul(2)
            .and_then(|n| start.checked_add(n))
            .ok_or_else(|| Error::new("Counter expiry is out of range"))?;
        let (id, key) = match scope {
            "PublicAccount" if key.bytes().all(|c| c.is_ascii_hexdigit()) => (key.to_string(), None),
            "SmsSend"
                if matches!(
                    key.split(':').next(),
                    Some("promo" | "notice" | "group" | "groups" | "pairs" | "pairs-held")
                ) =>
            {
                let digest = crate::user::single_use_hash(&format!("{scope}:{key}:{start}"))
                    .map_err(|err| Error::new(err.to_string()))?;
                (format!("{scope}:{digest}"), None)
            }
            "SmsSend" | "BridgeMedia" | "MapProvider" | "GitReview" => (format!("{scope}:{key}:{start}"), Some(key)),
            _ => return Err(Error::new("Unknown counter scope")),
        };
        if id.chars().count() > 255 {
            return Err(Error::new("Bucket key exceeds the storage limit"));
        }
        Ok(Self {
            id,
            scope,
            key,
            start,
            expire,
        })
    }

    fn find(&self, facade: &EntityFacade, lock: bool) -> Result<Option<EntityValue>, Error> {
        facade
            .find(ENTITY)?
            .eq("bucketId", Value::string(&self.id))
            .use_cache(false)
            .for_update(lock)
            .disable_authz()
            .one()
    }

    pub fn count(&self, facade: &EntityFacade) -> Result<i64, Error> {
        Ok(self.find(facade, false)?.as_ref().map_or(0, value))
    }

    /// A zero delta locks a shared budget across a check of several counters in the caller's transaction.
    /// None means the reservation was refused. A release never makes a bucket negative.
    pub fn adjust(&self, facade: &EntityFacade, delta: i64, limit: Option<i64>) -> Result<Option<i64>, Error> {
        let _authz = ExecutionContext::with_current(|ec| ec.disable_authz());
        facade
            .transactions_for(ENTITY)?
            .run(TransactionAttribute::UseOrBegin, None, || {
                let mut row = match self.find(facade, true)? {
                    Some(row) => row,
                    None if delta < 0 => return Ok(Some(0)),
                    None => {
                        let mut new = facade.make_value(ENTITY)?;
                        new.set("bucketId", Value::string(&self.id));
                        new.set("counterScope", Value::string(self.scope));
                        if let Some(key) = self.key {
                            new.set("counterKey", Value::string(key));
                        }
                        new.set("windowStartDate", stamp_value(self.start));
                        new.set("expireDate", stamp_value(self.expire));
                        new.set("countValue", Value::I64(0));
                        new.create_if_missing(facade)?;
                        self.find(facade, true)?
                            .ok_or_else(|| Error::new("Counter missing after create"))?
                    }
                };
                let next = value(&row)
                    .checked_add(delta)
                    .ok_or_else(|| Error::new("Counter overflow"))?
                    .max(0);
                if delta > 0 && limit.is_some_and(|cap| next > cap) {
                    return Ok(None);
                }
                if delta != 0 {
                    row.set("countValue", Value::I64(next));
                    row.set("lastCountDate", crate::user::now_effective_value());
                    row.update(facade)?;
                }
                Ok(Some(next))
            })
    }
}

fn value(row: &EntityValue) -> i64 {
    row.get("countValue")
        .and_then(|value| to_plain_string(value).parse().ok())
        .unwrap_or_default()
}

pub(super) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    rust_service!(map, adjust_bucket_counter)?;
    Ok(())
}

fn adjust_bucket_counter(
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, Error> {
    let text = |name: &str| {
        parameters
            .get(name)
            .and_then(Value::as_str)
            .ok_or_else(|| Error::new(format!("Missing {name}")))
    };
    let number = |name: &str| {
        parameters
            .get(name)
            .filter(|v| !v.is_null())
            .map(|v| {
                to_plain_string(v)
                    .parse::<i64>()
                    .map_err(|_| Error::new(format!("Invalid {name}")))
            })
            .transpose()
    };
    let bucket = Bucket::new(
        text("counterScope")?,
        text("counterKey")?,
        number("timeMillis")?.unwrap_or(-1),
        number("windowMillis")?.unwrap_or(DAY),
    )?;
    let adjusted = match number("delta")? {
        Some(delta) => bucket.adjust(facade, delta, number("limit")?)?,
        None => Some(bucket.count(facade)?),
    };
    Ok(BTreeMap::from([
        ("allowed".into(), Value::Bool(adjusted.is_some())),
        ("countValue".into(), adjusted.map_or(Value::Null, Value::I64)),
    ]))
}
