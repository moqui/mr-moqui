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

//! Server-owned identity and grant evidence for deferred service calls. An earlier allow is never authority to run.

use std::collections::BTreeMap;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use hmac::{KeyInit as _, Mac as _};
use moqui_lib::object::Value;
use serde::{Deserialize, Serialize};

use super::call::{self, CallOptions};
use crate::context::{AgentOrigin, Authz, Error, ErrorKind, ExecutionContext, Tarpit};
use crate::user::session::Narrowing;
use crate::user::{self, AuthInfo};

type Parameters = BTreeMap<String, Value>;

/// The narrowed users `ctx` worked for before its own user, whose narrowing its origin has: an internal login of one in
/// work it starts is as narrow ([`crate::user::session::set_user`]).
pub(super) fn narrowed_before(ctx: &ExecutionContext) -> Vec<(String, Narrowing)> {
    let session = ctx.session();
    let mut narrowed = session.narrowed_callers();
    narrowed.retain(|(user_id, _)| session.user_id() != Some(user_id));
    narrowed
}

/// Captured while the submitting frame is still on the stack, including for transaction callbacks.
#[derive(Clone, Debug, Default)]
pub(crate) struct Caller {
    pub(crate) user_name: Option<String>,
    pub(crate) origin: Option<AgentOrigin>,
    /// [`narrowed_before`] of the submitting context.
    pub(crate) narrowed: Vec<(String, Narrowing)>,
    pub(crate) proof: Option<Box<Proof>>,
    /// An unrestricted install's post-commit work can itself enqueue work after the file load ends.
    pub(crate) install: bool,
}

/// A fresh worker has no submitting stack. Recheck the concrete source of an inherited grant, then require that
/// the service's new decision match the original grant and its unnarrowed shadow (both supply row filters).
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Proof {
    user_id: Option<String>,
    service: String,
    grants: [Option<String>; 2],
    parent: Option<Parent>,
    scope: Option<serde_json::Value>,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
struct Parent {
    kind: String,
    name: String,
    action: String,
}

fn refused(why: &str) -> Error {
    Error::of_kind(ErrorKind::Unauthorized, format!("Queued work refused: {why}"))
}

/// A row editor must not be able to switch the caller to system work, retarget the call, or
/// transplant another row's authority. Sign the exact serialized call, including grant and origin.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StoredCall {
    body: String,
    mac: String,
}

fn queue_keys() -> Result<crate::seal::keyring::SigningKeys, Error> {
    use crate::seal::keyring::SERVER_GRANT;
    const LABEL: &str = "moqui service queue v1";
    // Unit test factories have no seal or persistent cookie key. Keep the same test key on worker threads.
    #[cfg(test)]
    let keys = crate::seal::keyring::signing_keys(SERVER_GRANT, LABEL, || Ok(zeroize::Zeroizing::new(vec![7; 32])));
    #[cfg(not(test))]
    let keys = user::purpose_keys(SERVER_GRANT, LABEL);
    keys.map_err(|err| Error::new(err.message()))
}

fn queue_mac(key: &[u8], row: &str, service: &str, body: &str) -> Result<hmac::Hmac<sha2::Sha256>, Error> {
    let mut mac = hmac::Hmac::<sha2::Sha256>::new_from_slice(key).map_err(|_| refused("unusable queue signing key"))?;
    mac.update(serde_json::json!([row, service]).to_string().as_bytes());
    mac.update(body.as_bytes());
    Ok(mac)
}

pub(super) fn sign(row: &str, service: &str, body: String) -> Result<String, Error> {
    let tag = queue_mac(queue_keys()?.signing_key(), row, service, &body)?
        .finalize()
        .into_bytes();
    serde_json::to_string(&StoredCall {
        body,
        mac: URL_SAFE_NO_PAD.encode(tag),
    })
    .map_err(|_| refused("cannot serialize queued work"))
}

pub(super) fn verify(row: &str, service: &str, text: &str) -> Result<String, Error> {
    let call: StoredCall = serde_json::from_str(text).map_err(|_| refused("missing or invalid signed call"))?;
    let tag = URL_SAFE_NO_PAD
        .decode(call.mac)
        .map_err(|_| refused("invalid queue signature"))?;
    let signed = queue_keys()?
        .verifying()
        .any(|(_, key)| queue_mac(key, row, service, &call.body).is_ok_and(|mac| mac.verify_slice(&tag).is_ok()));
    signed
        .then_some(call.body)
        .ok_or_else(|| refused("invalid queue signature"))
}

fn grants(info: &AuthInfo) -> [Option<String>; 2] {
    [Some(info), info.unnarrowed.as_deref()].map(|frame| {
        frame
            .and_then(|frame| frame.aacv.as_ref())
            .map(|grant| grant.artifact_authz_id.clone())
    })
}

impl Proof {
    pub(super) fn verify(&self, service: &str) -> Result<(), Error> {
        let info = ExecutionContext::with_current(ExecutionContext::top_authz_info)
            .flatten()
            .ok_or_else(|| refused("missing service frame"))?;
        if self.service != service || self.grants != grants(&info) || self.user_id != user::current_user_id()? {
            return Err(refused("the service, caller or authorizing grant changed"));
        }
        Ok(())
    }
}

impl Caller {
    /// An unrestricted install file may temporarily sign in to populate its demo data. Its callbacks are
    /// install work. A request, sync, agent or Tools import cannot get this privilege by disabling authorization.
    pub(super) fn trusted_load(ctx: &ExecutionContext) -> bool {
        ctx.authz_disabled()
            && (crate::entity::load_feed::seed_load_running() || ctx.install_worker())
            && super::pool::current_origin().is_none()
            && narrowed_before(ctx).is_empty()
            && !call::from_request()
    }

    /// A delegated user always submits under checked authority, even in an enclosing disableAuthz.
    pub(super) fn capture(ctx: &ExecutionContext, service: &str, parameters: &Parameters) -> Result<Self, Error> {
        if Self::trusted_load(ctx) {
            return Ok(Self {
                install: true,
                ..Self::default()
            });
        }
        let user_name = user::current_username()?;
        let user_id = user::current_user_id()?;
        if user_name.is_some() != user_id.is_some() {
            return Err(refused("incomplete caller identity"));
        }
        let origin = super::pool::current_origin();
        let narrowed = narrowed_before(ctx);
        if user_id.is_none() && ctx.authz_disabled() {
            return Ok(Self {
                user_name,
                origin,
                narrowed,
                proof: None,
                install: false,
            });
        }
        let info = ctx
            .top_authz_info()
            .ok_or_else(|| refused("missing submitting frame"))?;
        let mut parent = None;
        for frame in [Some(&info), info.unnarrowed.as_deref()].into_iter().flatten() {
            let (Some(record), Some(source)) = (&frame.aacv, &frame.grant_source) else {
                continue;
            };
            if record.artifact_type == "AT_SERVICE" && source.0 == service {
                continue;
            }
            // Parent parameters may contain secrets. Never persist them or replay a filtered grant without them.
            if !record.filter_map.is_empty() {
                return Err(refused("cannot replay a parameter-dependent parent grant"));
            }
            let source = Parent {
                kind: record.artifact_type.clone(),
                name: source.0.clone(),
                action: source.1.clone(),
            };
            if parent.as_ref().is_some_and(|other| other != &source) {
                return Err(refused("cannot replay two different parent grants"));
            }
            parent = Some(source);
        }
        let mut proof = Proof {
            user_id,
            service: service.to_owned(),
            grants: grants(&info),
            parent,
            scope: None,
        };
        if proof.user_id.is_some() {
            let saved = ctx.user_context().clone();
            let scope = call::queued_scope(ctx, service, parameters, proof.grants[0].as_deref(), None);
            *ctx.user_context() = saved;
            proof.scope = scope?;
        }
        Ok(Self {
            user_name,
            origin,
            narrowed,
            proof: Some(Box::new(proof)),
            install: false,
        })
    }

    /// Run on a fresh context. A scheduled job's history and lease are managed under a disabled guard, so
    /// setting only the service call option would leave the operation unchecked.
    pub(super) fn with_authority<T>(
        &self,
        ctx: &ExecutionContext,
        service: &str,
        parameters: &Parameters,
        body: impl FnOnce(Option<&Proof>) -> Result<T, Error>,
    ) -> Result<T, Error> {
        if self.install {
            if self.proof.is_some()
                || self.user_name.is_some()
                || self.origin.is_some()
                || !self.narrowed.is_empty()
                || user::current_user_id()?.is_some()
            {
                return Err(refused("install work cannot carry user authority"));
            }
            let _install = ctx.enter_install_worker();
            return body(None);
        }
        ctx.session().enter_scope(self.narrowed.clone());
        let Some(proof) = self.proof.as_deref() else {
            if self.user_name.is_some() {
                return Err(refused("missing submitting identity or authority"));
            }
            ctx.set_agent_origin(self.origin.clone());
            return body(None);
        };
        if let Some(name) = &self.user_name {
            user::internal_login_queued_user(name)?;
        }
        if user::current_user_id()? != proof.user_id
            || user::current_username()? != self.user_name
            || proof.service != call::whole_name(service)
        {
            return Err(refused("service or submitting user changed"));
        }
        ctx.set_agent_origin(self.origin.clone());
        let _checked = ctx.require_authz();
        if proof.user_id.is_some() {
            let current = call::queued_scope(
                ctx,
                &proof.service,
                parameters,
                proof.grants[0].as_deref(),
                proof.scope.as_ref(),
            )?;
            if current != proof.scope {
                return Err(refused("application scope changed"));
            }
        }
        if let Some(parent) = &proof.parent {
            ctx.push_checked(
                &parent.kind,
                &parent.name,
                &parent.action,
                Authz::Required,
                Tarpit::Skip,
                Some(&Parameters::new()),
            )?;
            ctx.untrack_hit();
        }
        let result = body(Some(proof));
        if proof.parent.is_some() {
            ctx.pop()?;
        }
        result
    }

    pub(super) fn invoke(
        &self,
        ctx: &ExecutionContext,
        name: &str,
        parameters: &Parameters,
        mut options: CallOptions,
    ) -> Result<Parameters, Error> {
        self.with_authority(ctx, name, parameters, |proof| {
            options.disable_authz = proof.is_none();
            call::queued_call(name, parameters, &options, proof)
        })
    }
}
