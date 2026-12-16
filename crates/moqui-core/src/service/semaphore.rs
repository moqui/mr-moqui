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

//! Service semaphore. The lock row is written with SQL on a reserve connection.

use std::collections::BTreeMap;
use std::time::{Duration, Instant};

use super::define::{SemaphoreMode, ServiceDef};
use crate::cluster::lock::Name;
use crate::context::Error;
use crate::entity::EntityFacade;
use moqui_lib::object::{to_plain_string, Value};
use sha2::{Digest, Sha256};

fn lock(key: &str) -> Name<'_> {
    Name::new("ServiceSemaphore", key)
}

pub(super) fn lock_key(name: &str, scope: &str) -> String {
    // A length prefix keeps separator characters unambiguous. Disjoint namespaces for literal and hashed keys.
    let key = format!("s{}:{name}{scope}", name.len());
    if key.len() <= 255 {
        key
    } else {
        format!("h{}", moqui_lib::codec::hex_encode(&Sha256::digest(key.as_bytes())))
    }
}

/// `None` when the service has no semaphore. The guard clears the row on drop.
pub(crate) fn take(
    def: &ServiceDef,
    parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<Option<Guard>, Error> {
    if def.semaphore == SemaphoreMode::None {
        return Ok(None);
    }
    let name = def.semaphore_name.clone().unwrap_or_else(|| def.name.clone());
    let scope = scope_value(def, parameters);
    let key = lock_key(&name, &scope);
    let owner = crate::cluster::linked_instance_id(facade).unwrap_or_else(owner_label);
    let started = Instant::now();
    let pause = if def.semaphore_sleep.is_zero() {
        Duration::from_millis(1)
    } else {
        def.semaphore_sleep
    };
    loop {
        let lease = lock(&key);
        if let Some(held) = lease.claim(facade, &owner, def.semaphore_ignore)? {
            return Ok(Some(Guard {
                facade: facade.clone(),
                key,
                token: held.token,
            }));
        }
        let (thread, time) = lease
            .holder(facade)?
            .map(|held| {
                let time = match crate::user::stamp_value(held.claimed) {
                    Value::Timestamp(stamp) => moqui_lib::format::format_timestamp(
                        stamp,
                        Some("yyyy-MM-dd HH:mm:ss.SSS"),
                        &crate::l10n::server_time_zone(),
                        "",
                    )
                    .unwrap_or_else(|_| stamp.to_string()),
                    _ => held.claimed.to_string(),
                };
                (held.owner, time)
            })
            .unwrap_or_default();
        if def.semaphore == SemaphoreMode::Fail {
            return Err(Error::new(format!(
                "An instance of service semaphore {name} with parameter value [{scope}] is already running (thread [{thread}], locked at {time}) and it is setup to fail on semaphore conflict."
            )));
        }
        if started.elapsed() >= def.semaphore_timeout {
            return Err(Error::new(format!(
                "An instance of service semaphore {name} with parameter value [{scope}] is already running (thread [{thread}], locked at {time}) and it is setup to wait on semaphore conflict, but the semaphore did not clear in {} seconds.",
                def.semaphore_timeout.as_secs()
            )));
        }
        std::thread::sleep(pause);
    }
}

pub(crate) struct Guard {
    facade: EntityFacade,
    key: String,
    token: String,
}

impl Drop for Guard {
    fn drop(&mut self) {
        if let Err(err) = lock(&self.key).release(&self.facade, &self.token) {
            tracing::warn!(error = %err, "semaphore clear failed");
        }
    }
}

/// Java's `parameterValue`: `_NA_` with no (or an empty) `semaphore-parameter`, `_NULL_` when that parameter is
/// missing or null, else its text, empty text included.
fn scope_value(def: &ServiceDef, parameters: &BTreeMap<String, Value>) -> String {
    let Some(name) = def.semaphore_parameter.as_deref().filter(|name| !name.is_empty()) else {
        return "_NA_".to_string();
    };
    match parameters.get(name) {
        None | Some(Value::Null) => "_NULL_".to_string(),
        Some(value) => to_plain_string(value),
    }
}

/// The thread, plus a number that is new on every call, so a hold can be told from a later hold
/// by the same thread.
fn owner_label() -> String {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let current = std::thread::current();
    let label = current.name().map(str::to_string).unwrap_or_else(|| {
        let id = current.id();
        format!("{id:?}")
    });
    let number = SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{label}#{number}")
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use moqui_lib::object::Value;

    use super::scope_value;
    use crate::service::define::ServiceDef;

    /// Java's `parameterValue`: `_NA_` with no parameter named, `_NULL_` when it is missing or null, else its text.
    #[test]
    fn the_scope_is_the_parameter_text_and_empty_text_is_kept() {
        let mut def = ServiceDef::implicit("lock#Row", "lock", "Row");
        let parameters = |value: Option<Value>| -> BTreeMap<String, Value> {
            value.map(|value| ("orderId".to_string(), value)).into_iter().collect()
        };
        assert_eq!(scope_value(&def, &parameters(None)), "_NA_");
        def.semaphore_parameter = Some(String::new());
        assert_eq!(scope_value(&def, &parameters(Some(Value::string("A")))), "_NA_");
        def.semaphore_parameter = Some("orderId".to_string());
        assert_eq!(scope_value(&def, &parameters(None)), "_NULL_");
        assert_eq!(scope_value(&def, &parameters(Some(Value::Null))), "_NULL_");
        assert_eq!(scope_value(&def, &parameters(Some(Value::string("")))), "");
        assert_eq!(scope_value(&def, &parameters(Some(Value::string("A")))), "A");
    }
}
