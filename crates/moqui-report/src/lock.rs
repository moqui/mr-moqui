//! Short-lived monitoring leases, released only by the operation that claimed the scope.

use std::time::Duration;

use super::{Error, ExecutionContext};
use moqui_core::cluster::lock::Name;
use moqui_core::entity::EntityFacade;

pub fn claim(ec: &ExecutionContext, entity: &EntityFacade, scope: &str, ttl: i64) -> Result<Option<String>, Error> {
    let owner = moqui_core::cluster::instance_id(ec.factory()).unwrap_or_else(|| std::process::id().to_string());
    Ok(Name::new("MonitorScope", scope)
        .claim(entity, &owner, Duration::from_millis(ttl.max(1) as u64))?
        .map(|held| held.token))
}

pub fn release(_ec: &ExecutionContext, entity: &EntityFacade, scope: &str, token: &str) {
    if let Err(error) = Name::new("MonitorScope", scope).release(entity, token) {
        tracing::warn!(scope, %error, "could not give back a monitoring scope lease");
    }
}
