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

//! What a removal takes from whoever holds the instance's volumes, or a copy of them (a removal keeps them unless
//! asked): the instance keeps its link key and its database's password there.
//!
//! - **Its link.** An instance wanted removed is no link's and gets no unseal by transit, whatever key it shows
//!   ([`crate::link::is_removed`]), and the link key and proof key the manager pinned are forgotten
//!   ([`crate::link::close_removed`]): a provision makes a container with a key of its own, and the old one stays a
//!   stranger's.
//! - **Its database user.** The user the provision made is locked on its server: it signs in no more, and its database
//!   stays as it is. That opens the server's admin login, so it is an action of its own (`IatLockDatabase`,
//!   [`lock`]) after the removal, which it never holds up: it runs at once under the environment's machine access, or
//!   once an approver opens its lease, and can be asked for again on the instance's page.

use moqui_core::context::ExecutionContext;
use moqui_core::entity::EntityFacade;
use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;
use moqui_vault_server::lease::LeaseRegistry;

use crate::actions;
use crate::common::{fail, field, find, host_needs_key, INSTANCE_DEPENDENCY, INSTANCE_DETAIL, INSTANCE_SECRET};
use crate::common::{one, rows};
use crate::plan::{self, AdminSource, DatabaseUse, Destination, Reach};
use crate::provision::Outcome;

/// The verb of the action that locks a removed instance's database user.
pub(crate) const LOCK: &str = "lock-database";

/// The database user the removed instance `instance_id` left on a server that is there: none when it has no database
/// dependency, none was made for it, or another instance signs in as the same user.
fn left(facade: &EntityFacade, instance_id: &str) -> Result<Option<DatabaseUse>, LibError> {
    let made = find(facade, INSTANCE_SECRET)?
        .eq("appInstanceId", Value::string(instance_id))
        .eq("secretName", Value::string("dbPassword"))
        .one()?
        .is_some_and(|secret| !field(&secret, "depositedDate").is_empty());
    let Some(dependency) = rows(facade, INSTANCE_DEPENDENCY, "appInstanceId", instance_id)?
        .into_iter()
        .find(|dependency| made && field(dependency, "dependencyRole") == "database")
    else {
        return Ok(None);
    };
    let server_id = field(&dependency, "dependsOnInstanceId");
    let (key, server) = if server_id.is_empty() {
        ("databaseHostId", field(&dependency, "databaseHostId"))
    } else {
        if !plan::is_made(&plan::instance(facade, &server_id)?) {
            return Ok(None);
        }
        ("dependsOnInstanceId", server_id)
    };
    let user = field(&plan::instance(facade, instance_id)?, "databaseUser");
    for other in rows(facade, INSTANCE_DEPENDENCY, key, &server)? {
        let other_id = field(&other, "appInstanceId");
        if other_id == instance_id || field(&other, "dependencyRole") != "database" {
            continue;
        }
        let other = one(facade, INSTANCE_DETAIL, "appInstanceId", &other_id)?;
        if other.is_some_and(|row| field(&row, "databaseUser") == user && plan::is_made(&row)) {
            return Ok(None);
        }
    }
    plan::database_of(facade, instance_id)
}

/// The database user to lock, and where the logins that takes go.
fn planned(facade: &EntityFacade, instance_id: &str) -> Result<(DatabaseUse, Vec<Destination>), LibError> {
    if !crate::link::is_removed(&plan::instance(facade, instance_id)?) {
        return Err(fail(format!(
            "AppInstance {instance_id} is not removed: its database user is locked once it is"
        )));
    }
    let database = left(facade, instance_id)?
        .ok_or_else(|| fail(format!("AppInstance {instance_id} left no database user to lock")))?;
    let mut destinations = Vec::new();
    if let AdminSource::Leased(binding) = &database.admin {
        destinations.push(database.admin_destination(binding));
    }
    if let Reach::Network { host, .. } = &database.reach {
        if host_needs_key(host) {
            destinations.push(plan::host_destination(host));
        }
    }
    Ok((database, destinations))
}

/// The vault items the lock opens, the operation its lease names, and whether machine access opens them
/// ([`actions::needs`]).
pub(crate) fn needs(facade: &EntityFacade, instance_id: &str) -> Result<(Vec<String>, String, bool), LibError> {
    let (_, destinations) = planned(facade, instance_id)?;
    let environment = plan::environment_of(facade, &plan::instance(facade, instance_id)?)?;
    Ok((
        plan::bindings(&destinations),
        plan::operation(LOCK, instance_id, &destinations, &[])?,
        plan::machine_access(facade, &environment, &destinations)?,
    ))
}

/// Locks the removed instance's database user, under `lease_id` or the environment's machine access; an action row
/// records it.
pub(crate) fn lock(
    facade: &EntityFacade,
    registry: &LeaseRegistry,
    instance_id: &str,
    lease_id: Option<&str>,
) -> Result<Outcome, LibError> {
    let (database, destinations) = planned(facade, instance_id)?;
    let (bindings, operation, machine) = needs(facade, instance_id)?;
    let environment = plan::environment_of(facade, &plan::instance(facade, instance_id)?)?;
    actions::check_caller(&environment)?;
    let opened = actions::open_authority(
        facade,
        registry,
        &field(&environment, "environmentId"),
        &field(&environment, "vaultId"),
        machine,
        &bindings,
        &plan::places(&destinations),
        &operation,
        lease_id,
    );
    let opened = match opened {
        Ok(opened) => opened,
        Err(err) => {
            let why = err.message();
            actions::record(facade, instance_id, LOCK, actions::REFUSED, lease_id, false, why)?;
            return Err(err);
        }
    };
    let lease = opened.lease_id.clone();
    let action_id = actions::record(
        facade,
        instance_id,
        LOCK,
        actions::RUNNING,
        lease.as_deref(),
        opened.machine,
        "",
    )?;
    let body = || {
        let AdminSource::Leased(binding) = &database.admin else {
            return Err(fail("The database server's admin login is a vault item"));
        };
        let admin = crate::provision::leased_admin(&database, binding)?;
        crate::provision::lock_on(&database, &admin, instance_id)
    };
    let ran = match &lease {
        Some(lease_id) => moqui_vault_server::lease::run_under(lease_id, body),
        None => body(),
    };
    actions::end_lease(facade, registry, &opened);
    let report = vec![format!("locked user {} on {}", database.user, database.on)];
    match ran {
        Ok(()) => crate::provision::finish(facade, &action_id, &opened, Ok(()), report),
        Err(err) => crate::provision::finish(facade, &action_id, &opened, Err(err), Vec::new()),
    }
}

/// Asks for the lock of the database user a removal left, once the instance is removed: the lines its report says of
/// it. A failure is logged and said, and the removal stands.
pub(crate) fn lock_after(facade: &EntityFacade, instance_id: &str) -> Vec<String> {
    let asked = (|| -> Result<Option<String>, LibError> {
        let Some(database) = left(facade, instance_id)? else {
            return Ok(None);
        };
        let who = format!("database user {} on {}", database.user, database.on);
        let factory = ExecutionContext::with_current(|ec| std::sync::Arc::clone(ec.factory()))
            .ok_or_else(|| fail("a lock is asked for in an execution context"))?;
        let registry = moqui_vault_server::lease::registry(&factory);
        let asked = actions::request_as(&factory, facade, &registry, instance_id, LOCK, false, false)?;
        Ok(Some(match asked.lease_id {
            Some(lease_id) => format!(
                "the {who} is locked once an approver opens lease {lease_id} (action {})",
                asked.action_id
            ),
            None => format!("the {who} was locked (action {})", asked.action_id),
        }))
    })();
    match asked {
        Ok(line) => line.into_iter().collect(),
        Err(err) => {
            let line = format!(
                "the database user of AppInstance {instance_id} was not locked, and signs in with its password until it \
                 is (Lock database user): {}",
                err.message()
            );
            tracing::error!("Instances: {line}");
            vec![line]
        }
    }
}
