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
//! The remote domains an administrator blocked (`moqui.xmpp.XmppRemoteDomain` with a `blockedDate`), kept in the
//! [`Blocks`] a node's federation works by. Read at the start and every [`EVERY`], so a change made on any node of a
//! cluster, or by a data load, holds on each: the domain's streams close, none opens either way, and its calls end. What
//! a user or room takes of a blocked domain is decided on the row itself (`XmppFederation.js`), at once.

use std::sync::{Arc, Weak};
use std::time::Duration;

use moqui_core::context::ExecutionContextFactory;
use moqui_core::entity::Condition;
use moqui_xmpp::s2s::limits::Blocks;

/// How often the rows are read.
const EVERY: Duration = Duration::from_secs(10);

const DOMAIN: &str = "moqui.xmpp.XmppRemoteDomain";

/// The blocked domains now.
fn read(factory: &Arc<ExecutionContextFactory>) -> Result<Vec<String>, String> {
    let facade = factory.entity().ok_or_else(|| "no entity facade".to_string())?;
    let context = factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let rows = facade
        .find(DOMAIN)
        .and_then(|find| {
            find.condition(Condition::is_not_null("blockedDate"))
                .select_field("remoteDomain")
                .disable_authz()
                .list()
        })
        .map_err(|err| err.to_string())?;
    Ok(rows
        .iter()
        .filter_map(|row| {
            row.get("remoteDomain")
                .and_then(|domain| domain.as_str().map(str::to_string))
        })
        .collect())
}

/// Take the rows into `blocks`, and end the calls of the domains they block.
fn refresh(factory: &Arc<ExecutionContextFactory>, blocks: &Arc<Blocks>) {
    match read(factory) {
        Ok(domains) => {
            if blocks.set(domains) {
                tracing::info!("XMPP s2s: blocked domains: {}", blocks.list().join(", "));
                #[cfg(feature = "sip")]
                crate::sip::end_blocked_calls(blocks);
            }
        }
        // what was blocked stays blocked
        Err(err) => tracing::error!("XMPP s2s: the blocked domains were not read: {err}"),
    }
}

/// Keep `blocks` as the rows are, on `runtime`, while its federation holds it.
pub(crate) fn keep(factory: &Arc<ExecutionContextFactory>, blocks: &Arc<Blocks>, runtime: &tokio::runtime::Handle) {
    let (factory, blocks): (Weak<_>, Weak<_>) = (Arc::downgrade(factory), Arc::downgrade(blocks));
    runtime.spawn(async move {
        let mut tick = tokio::time::interval(EVERY);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let (Some(factory), Some(blocks)) = (factory.upgrade(), blocks.upgrade()) else {
                return;
            };
            if tokio::task::spawn_blocking(move || refresh(&factory, &blocks))
                .await
                .is_err()
            {
                tracing::error!("XMPP s2s: reading the blocked domains failed");
            }
        }
    });
}
