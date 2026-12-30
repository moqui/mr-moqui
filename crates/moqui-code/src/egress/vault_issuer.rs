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

//! Live vault-lease [`Issuer`] bridge (plan 05 §4, 32 §2, D77, D99).
//!
//! Connects [`super::Broker`] to:
//! 1. [`super::lease::check_dispatch`] & [`super::lease::use_lease`] (which enforce `backup::effects_open`,
//!    `ops::admit` kill switches, revocation sequences, approval state, and lease expiry), and
//! 2. `moqui_core::vault_hooks::machine_run` + `leased(...)` (reusing `crates/moqui-vault-server` per D99) or an
//!    injected secret reader for tests.
//!
//! Every issued credential value is tracked in `held()` so [`super::scan`] withholds any leak back to an agent.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use moqui_core::entity::EntityFacade;
use moqui_lib::object::to_plain_string;
use moqui_lib::sync::lock;

use super::lease::{check_dispatch, use_lease};
use super::{Credential, Issuer, Tool};
use crate::support::now_millis;

/// Lease binding for one tool on this broker instance.
#[derive(Clone, Debug)]
pub struct ToolLeaseBinding {
    pub lease_id: String,
    pub operation_id: String,
    pub env_var: &'static str,
    pub vault_binding: String,
    pub vault_field: Option<String>,
    pub environment_id: String,
    pub held_revocation_seq: i64,
}

/// Secret material resolver: defaults to `moqui_core::vault_hooks::machine_run` (reusing `moqui-vault-server`, D99).
pub trait VaultSecretReader: Send + Sync {
    fn read_secret(&self, env_id: &str, binding: &str, field: Option<&str>, op: &str) -> Result<String, String>;
}

/// Production reader backed by MR Moqui's existing vault hooks (`crates/moqui-vault-server`, D99).
#[derive(Debug, Default)]
pub struct CoreVaultReader;

impl VaultSecretReader for CoreVaultReader {
    fn read_secret(&self, env_id: &str, binding: &str, field: Option<&str>, op: &str) -> Result<String, String> {
        let bindings = [binding.to_owned()];
        let val = moqui_core::vault_hooks::machine_run(env_id, &bindings, op, || {
            moqui_core::vault_hooks::leased(binding, field)
        })
        .map_err(|e| format!("vault lease {binding}: {}", e.message()))?;
        Ok(to_plain_string(&val))
    }
}

/// [`Issuer`] backed by `AgentBrokerLease` (`egress::lease`) + MR Moqui Vault (`vault_hooks`).
pub struct VaultLeaseIssuer {
    facade: EntityFacade,
    broker_instance: String,
    bindings: BTreeMap<Tool, ToolLeaseBinding>,
    reader: Arc<dyn VaultSecretReader>,
    held: Mutex<Vec<String>>,
    fixed_now: Option<i64>,
}

impl VaultLeaseIssuer {
    #[must_use]
    pub fn new(
        facade: EntityFacade,
        broker_instance: impl Into<String>,
        bindings: BTreeMap<Tool, ToolLeaseBinding>,
        reader: Arc<dyn VaultSecretReader>,
    ) -> Self {
        Self {
            facade,
            broker_instance: broker_instance.into(),
            bindings,
            reader,
            held: Mutex::default(),
            fixed_now: None,
        }
    }

    #[must_use]
    pub fn with_now(mut self, now: i64) -> Self {
        self.fixed_now = Some(now);
        self
    }

    fn now(&self) -> i64 {
        self.fixed_now.unwrap_or_else(now_millis)
    }
}

impl Issuer for VaultLeaseIssuer {
    fn issue(&self, tool: Tool) -> Result<Credential, String> {
        let binding = self
            .bindings
            .get(&tool)
            .ok_or_else(|| format!("no lease binding for {}", tool.program()))?;
        let now = self.now();

        // 1. Check dispatch gate: restore gate, kill switches, revocation sequence, approval, expiry.
        match check_dispatch(
            &self.facade,
            &binding.lease_id,
            &self.broker_instance,
            &binding.operation_id,
            binding.held_revocation_seq,
            now,
        ) {
            Ok(Ok(())) => {}
            Ok(Err(refusal)) => return Err(format!("lease refused: {refusal:?}")),
            Err(err) => return Err(format!("lease check failed: {err}")),
        }

        // 2. Record lease use in the database BEFORE reading secret material from the vault.
        match use_lease(
            &self.facade,
            &binding.lease_id,
            &self.broker_instance,
            &binding.operation_id,
            now,
        ) {
            Ok(Ok(_seq)) => {}
            Ok(Err(refusal)) => return Err(format!("lease use refused: {refusal:?}")),
            Err(err) => return Err(format!("lease use failed: {err}")),
        }

        // 3. Read secret via existing MR Moqui vault hooks (D99) and record in held() for leak scanning.
        let op = format!("moqui-egress {} {}", tool.program(), binding.operation_id);
        let secret = self.reader.read_secret(
            &binding.environment_id,
            &binding.vault_binding,
            binding.vault_field.as_deref(),
            &op,
        )?;
        {
            let mut h = lock(&self.held);
            if !h.contains(&secret) {
                h.push(secret.clone());
            }
        }
        Ok(Credential {
            env: vec![(binding.env_var, secret)],
        })
    }

    fn signed_in(&self, tool: Tool) -> bool {
        let Some(binding) = self.bindings.get(&tool) else {
            return false;
        };
        matches!(
            check_dispatch(
                &self.facade,
                &binding.lease_id,
                &self.broker_instance,
                &binding.operation_id,
                binding.held_revocation_seq,
                self.now(),
            ),
            Ok(Ok(()))
        )
    }

    fn held(&self) -> Vec<String> {
        lock(&self.held).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::egress::lease::{ask, revoke_lease, Ask, ROUTE};
    use moqui_lib::object::Value;

    struct StaticReader(String);
    impl VaultSecretReader for StaticReader {
        fn read_secret(&self, _e: &str, _b: &str, _f: Option<&str>, _o: &str) -> Result<String, String> {
            Ok(self.0.clone())
        }
    }

    fn seed_route(facade: &EntityFacade, route_id: &str) {
        let mut r = facade.make_value(ROUTE).unwrap();
        r.set("routeId", Value::string(route_id));
        r.set("tenantId", Value::string("t1"));
        r.set("cellId", Value::string("cell-1"));
        r.set("vaultItemId", Value::string("smithy-token"));
        r.set("fieldName", Value::string("token"));
        r.set("originUrl", Value::string("https://smithy.lab.local"));
        r.set("operationsText", Value::string("smithy.mr.view\nsmithy.mr.list"));
        r.set("approvalEnumId", Value::string("machine"));
        r.set("enabled", Value::string("Y"));
        r.set("revision", Value::I64(1));
        r.set("revocationSeq", Value::I64(0));
        r.create(facade).unwrap();
    }

    #[test]
    fn vault_lease_issuer_enforces_revocation_and_tracks_held_secrets() {
        let facade = crate::state_lease::tests::facade();
        seed_route(&facade, "r-smithy");

        let now = 1_800_000_000_000;
        let lease = ask(
            &facade,
            &Ask {
                broker_instance: "broker-1".into(),
                request_id: "req-1".into(),
                route_id: "r-smithy".into(),
                operation_id: "smithy.mr.view".into(),
                expected_revision: 1,
                ephemeral_key: "pk-1".into(),
                run: None,
                not_after: None,
            },
            now,
        )
        .unwrap()
        .unwrap();

        let mut bindings = BTreeMap::new();
        bindings.insert(
            Tool::Smithy,
            ToolLeaseBinding {
                lease_id: lease.lease_id.clone(),
                operation_id: "smithy.mr.view".into(),
                env_var: "MOQUI_SMITHY_TOKEN",
                vault_binding: "Smithy:default:token".into(),
                vault_field: Some("token".into()),
                environment_id: "env-lab".into(),
                held_revocation_seq: 0,
            },
        );
        let issuer = VaultLeaseIssuer::new(
            facade.clone(),
            "broker-1",
            bindings,
            Arc::new(StaticReader("vault-secret-smithy-9999".into())),
        )
        .with_now(now);

        assert!(issuer.signed_in(Tool::Smithy));
        assert!(!issuer.signed_in(Tool::Aws));
        let cred = issuer.issue(Tool::Smithy).unwrap();
        assert_eq!(cred.env[0].0, "MOQUI_SMITHY_TOKEN");
        assert!(issuer.held().contains(&"vault-secret-smithy-9999".to_owned()));

        // Once the lease is revoked, signed_in drops to false and issue() refuses immediately.
        revoke_lease(&facade, &lease.lease_id).unwrap();
        assert!(!issuer.signed_in(Tool::Smithy));
        assert!(issuer.issue(Tool::Smithy).is_err());
    }
}
