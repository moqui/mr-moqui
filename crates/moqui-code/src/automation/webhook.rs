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

//! Webhook triggers (plan 08 §9).
//!
//! [`receive`] checks in this order: body size, hook and token, enabled trigger, signature over the raw body. Only
//! then does it parse the body. It keeps only the enrolled fields, scans them for secrets, and holds a delivery with
//! a match. A replay key accepts one delivery across members; a coalescing window joins deliveries to one queued
//! occurrence. The full hook URL with its token is shown once, at enrollment or rotation, to the human.

use moqui_core::entity::{EntityFacade, EntityValue};
use moqui_db::sql::Condition;
use moqui_lib::error::Error;
use moqui_lib::object::Value;
use serde_json::json;

use super::schedule::{admit, Claimed};
use super::{lock_trigger, random_hex, same, sha256_hex, Refusal, DEDUPE, DELIVERY, HOOK, MAX_BODY, TRIGGER};
use crate::support::{in_tx, int_of, json_text, millis_of, stamp, text_of};

/// Redeems a signature secret reference inside the broker, for one exact hook.
pub trait SecretBroker {
    fn redeem(&self, secret_ref: &str, hook_id: &str) -> Option<Vec<u8>>;
}

/// The hook settings a user enrolls.
#[derive(Debug, Clone, Default)]
pub struct HookSpec {
    pub signature_required: bool,
    pub secret_ref: Option<String>,
    /// Defaults to `X-Hub-Signature-256`, with the `sha256=` prefix and hex encoding.
    pub signature_header: Option<String>,
    /// The header that carries the sender's delivery ID. Without one, the body hash is the replay key.
    pub replay_header: Option<String>,
    pub coalesce_window_s: i64,
    pub fields: Vec<String>,
    pub prompt_template: String,
}

/// Enroll a hook on a webhook task. Returns the hook ID and the bearer token; only its hash is stored.
///
/// # Errors
///
/// A storage failure.
pub fn enroll(
    facade: &EntityFacade,
    user: &str,
    trigger_id: &str,
    spec: &HookSpec,
) -> Result<Result<(String, String), Refusal>, Error> {
    in_tx(facade, TRIGGER, || {
        let Some(trigger) = lock_trigger(facade, trigger_id)? else {
            return Ok(Err(Refusal::NotFound));
        };
        if text_of(&trigger, "createdByUserId").as_deref() != Some(user) {
            return Ok(Err(Refusal::NotOwner));
        }
        if text_of(&trigger, "scheduleKind").as_deref() != Some("webhook") {
            return Ok(Err(Refusal::Invalid("the task is not a webhook task")));
        }
        if spec.signature_required && spec.secret_ref.is_none() {
            return Ok(Err(Refusal::Invalid("a required signature needs a secret reference")));
        }
        let existing = facade
            .find(HOOK)?
            .eq("triggerId", Value::string(trigger_id))
            .disable_authz()
            .one()?;
        let mut hook = match existing {
            Some(hook) => hook,
            None => {
                let mut hook = facade.make_value(HOOK)?;
                hook.set("triggerId", Value::string(trigger_id));
                hook.set("hookId", Value::string(format!("hk{}", random_hex(12)?)));
                hook.set("tokenVersion", Value::I64(0));
                hook.create(facade)?;
                hook
            }
        };
        let token = random_hex(32)?;
        hook.set("tokenHash", Value::string(sha256_hex(token.as_bytes())));
        hook.set(
            "tokenVersion",
            Value::I64(int_of(&hook, "tokenVersion").unwrap_or(0) + 1),
        );
        hook.set(
            "signatureRequired",
            Value::string(if spec.signature_required { "Y" } else { "N" }),
        );
        hook.set("secretRef", spec.secret_ref.as_ref().map_or(Value::Null, Value::string));
        hook.set(
            "signatureHeader",
            Value::string(
                spec.signature_header
                    .clone()
                    .unwrap_or_else(|| "X-Hub-Signature-256".into()),
            ),
        );
        hook.set("signaturePrefix", Value::string("sha256="));
        hook.set("signatureEncoding", Value::string("hex"));
        hook.set(
            "replayKeyTemplate",
            spec.replay_header.as_ref().map_or(Value::Null, Value::string),
        );
        hook.set("coalesceWindowSeconds", Value::I64(spec.coalesce_window_s.max(0)));
        hook.set("inputFieldsJson", Value::string(json_text(&json!(spec.fields))));
        hook.set("promptTemplate", Value::string(&spec.prompt_template));
        hook.update(facade)?;
        Ok(Ok((text_of(&hook, "hookId").unwrap_or_default(), token)))
    })
}

/// Replace the token. The old token fails from the commit on.
///
/// # Errors
///
/// A storage failure.
pub fn rotate(facade: &EntityFacade, user: &str, trigger_id: &str) -> Result<Result<String, Refusal>, Error> {
    in_tx(facade, TRIGGER, || {
        let Some(trigger) = lock_trigger(facade, trigger_id)? else {
            return Ok(Err(Refusal::NotFound));
        };
        if text_of(&trigger, "createdByUserId").as_deref() != Some(user) {
            return Ok(Err(Refusal::NotOwner));
        }
        let Some(mut hook) = facade
            .find(HOOK)?
            .eq("triggerId", Value::string(trigger_id))
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::NotFound));
        };
        let token = random_hex(32)?;
        hook.set("tokenHash", Value::string(sha256_hex(token.as_bytes())));
        hook.set(
            "tokenVersion",
            Value::I64(int_of(&hook, "tokenVersion").unwrap_or(0) + 1),
        );
        hook.update(facade)?;
        Ok(Ok(token))
    })
}

/// One HTTP delivery to `/hooks/{hookId}/{token}`.
#[derive(Debug, Clone)]
pub struct Request<'a> {
    pub hook_id: &'a str,
    pub token: &'a str,
    pub method: &'a str,
    pub content_type: &'a str,
    pub headers: &'a [(String, String)],
    pub body: &'a [u8],
}

impl Request<'_> {
    fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// What the hook did with a delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Received {
    pub delivery_id: String,
    /// `accepted`, `duplicate`, `coalesced` or `held`.
    pub outcome: String,
    pub occurrence: Option<Claimed>,
}

/// HMAC-SHA256 over raw bytes.
#[must_use]
pub fn hmac_sha256(key: &[u8], data: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(data).finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .into()
}

/// Receive one delivery.
///
/// # Errors
///
/// A storage failure.
pub fn receive(
    facade: &EntityFacade,
    request: &Request<'_>,
    broker: &dyn SecretBroker,
    now: i64,
) -> Result<Result<Received, Refusal>, Error> {
    if request.body.len() > MAX_BODY {
        return Ok(Err(Refusal::TooLarge));
    }
    let Some(found) = facade
        .find(HOOK)?
        .eq("hookId", Value::string(request.hook_id))
        .disable_authz()
        .one()?
    else {
        return Ok(Err(Refusal::BadToken));
    };
    let stored = text_of(&found, "tokenHash").unwrap_or_default();
    if !same(stored.as_bytes(), sha256_hex(request.token.as_bytes()).as_bytes()) {
        return Ok(Err(Refusal::BadToken));
    }
    let trigger_id = text_of(&found, "triggerId").unwrap_or_default();
    // the signature is checked before the body is parsed or stored
    let header = text_of(&found, "signatureHeader").unwrap_or_else(|| "X-Hub-Signature-256".into());
    let verified = match request.header(&header) {
        None if text_of(&found, "signatureRequired").as_deref() == Some("Y") => {
            return Ok(Err(Refusal::SignatureMissing));
        }
        None => false,
        Some(given) => {
            let prefix = text_of(&found, "signaturePrefix").unwrap_or_default();
            let given = given.strip_prefix(prefix.as_str()).unwrap_or(given);
            let secret = text_of(&found, "secretRef").and_then(|r| broker.redeem(&r, request.hook_id));
            let Some(secret) = secret else {
                return Ok(Err(Refusal::BadSignature));
            };
            let want = moqui_lib::codec::hex_encode(&hmac_sha256(&secret, request.body));
            if !same(want.as_bytes(), given.trim().to_ascii_lowercase().as_bytes()) {
                return Ok(Err(Refusal::BadSignature));
            }
            true
        }
    };
    let Ok(serde_json::Value::Object(body)) = serde_json::from_slice::<serde_json::Value>(request.body) else {
        return Ok(Err(Refusal::BadBody));
    };
    in_tx(facade, TRIGGER, || {
        // two members with one replay key meet at this lock
        let Some(trigger) = lock_trigger(facade, &trigger_id)? else {
            return Ok(Err(Refusal::Disabled));
        };
        if text_of(&trigger, "paused").as_deref() == Some("Y") {
            return Ok(Err(Refusal::Disabled));
        }
        let Some(hook) = facade
            .find(HOOK)?
            .eq("triggerId", Value::string(&trigger_id))
            .disable_authz()
            .one()?
        else {
            return Ok(Err(Refusal::Disabled));
        };
        let replay = match text_of(&hook, "replayKeyTemplate").and_then(|h| request.header(&h).map(str::to_string)) {
            Some(id) => sha256_hex(format!("id:{id}").as_bytes()),
            None => sha256_hex(request.body),
        };
        if let Some(seen) = dedupe(facade, &trigger_id, &replay)? {
            return Ok(Ok(Received {
                delivery_id: text_of(&seen, "lastDeliveryId").unwrap_or_default(),
                outcome: "duplicate".into(),
                occurrence: None,
            }));
        }
        let fields: Vec<String> =
            serde_json::from_str(&text_of(&hook, "inputFieldsJson").unwrap_or_default()).unwrap_or_default();
        let projected: serde_json::Map<String, serde_json::Value> = fields
            .iter()
            .filter_map(|f| body.get(f).map(|v| (f.clone(), v.clone())))
            .collect();
        let missing = projected.len() < fields.len();
        let held = crate::egress::scan::holds(&json_text(&serde_json::Value::Object(projected.clone())), &[]);
        let mut delivery = facade.make_value(DELIVERY)?;
        delivery.set_sequenced_id_primary(facade)?;
        let delivery_id = text_of(&delivery, "deliveryId").unwrap_or_default();
        delivery.set("triggerId", Value::string(&trigger_id));
        delivery.set("receivedDate", stamp(now));
        delivery.set("method", Value::string(request.method));
        delivery.set("contentType", Value::string(request.content_type));
        delivery.set(
            "bodyBytes",
            Value::I64(i64::try_from(request.body.len()).unwrap_or(i64::MAX)),
        );
        delivery.set("signatureVerified", Value::string(if verified { "Y" } else { "N" }));
        delivery.set("missingFields", Value::string(if missing { "Y" } else { "N" }));
        mark(facade, &trigger_id, &replay, "replay", &delivery_id, None, None, now)?;
        if held {
            delivery.set("outcomeEnumId", Value::string("held"));
            delivery.set(
                "errorText",
                Value::string("a secret-shaped value is in an enrolled field"),
            );
            delivery.create(facade)?;
            return Ok(Err(Refusal::Held));
        }
        let window = int_of(&hook, "coalesceWindowSeconds").unwrap_or(0);
        let coalesce_key = sha256_hex(format!("coalesce:{trigger_id}").as_bytes());
        if window > 0 {
            if let Some(open) = dedupe(facade, &trigger_id, &coalesce_key)? {
                let slot = text_of(&open, "slotKey").unwrap_or_default();
                let queued = facade
                    .find(super::OCCURRENCE)?
                    .eq("triggerId", Value::string(&trigger_id))
                    .eq("slotKey", Value::string(&slot))
                    .eq("statusId", Value::string("queued"))
                    .disable_authz()
                    .count()?;
                if millis_of(&open, "windowEndDate").is_some_and(|end| end > now) && queued > 0 {
                    delivery.set("outcomeEnumId", Value::string("coalesced"));
                    delivery.set("pendingWindow", Value::string("Y"));
                    delivery.create(facade)?;
                    let mut open = open;
                    open.set("lastDeliveryId", Value::string(&delivery_id));
                    open.update(facade)?;
                    return Ok(Ok(Received {
                        delivery_id,
                        outcome: "coalesced".into(),
                        occurrence: None,
                    }));
                }
                open.delete(facade)?;
            }
        }
        let template = text_of(&hook, "promptTemplate").unwrap_or_default();
        let prompt = render(&template, &projected);
        let slot = format!("hook:{delivery_id}");
        let claimed = admit(facade, &trigger, &slot, now, Some(&prompt), now)?;
        if claimed.status == "skipped" {
            // a deferred delivery may be sent again
            if let Some(mark) = dedupe(facade, &trigger_id, &replay)? {
                mark.delete(facade)?;
            }
            delivery.set("outcomeEnumId", Value::string("deferred"));
            delivery.set("errorText", Value::string(claimed.reason.clone().unwrap_or_default()));
            delivery.create(facade)?;
            return Ok(Err(Refusal::RateLimited));
        }
        if window > 0 {
            mark(
                facade,
                &trigger_id,
                &coalesce_key,
                "coalesce",
                &delivery_id,
                Some(now + window * 1000),
                Some(&slot),
                now,
            )?;
        }
        delivery.set("outcomeEnumId", Value::string("accepted"));
        delivery.create(facade)?;
        Ok(Ok(Received {
            delivery_id,
            outcome: "accepted".into(),
            occurrence: Some(claimed),
        }))
    })
}

fn dedupe(facade: &EntityFacade, trigger_id: &str, key: &str) -> Result<Option<EntityValue>, Error> {
    facade
        .find(DEDUPE)?
        .eq("triggerId", Value::string(trigger_id))
        .eq("keyHash", Value::string(key))
        .disable_authz()
        .one()
}

#[allow(clippy::too_many_arguments)]
fn mark(
    facade: &EntityFacade,
    trigger_id: &str,
    key: &str,
    kind: &str,
    delivery_id: &str,
    window_end: Option<i64>,
    slot: Option<&str>,
    now: i64,
) -> Result<(), Error> {
    let mut row = facade.make_value(DEDUPE)?;
    row.set("triggerId", Value::string(trigger_id));
    row.set("keyHash", Value::string(key));
    row.set("kindEnumId", Value::string(kind));
    row.set("firstDate", stamp(now));
    row.set("lastDeliveryId", Value::string(delivery_id));
    if let Some(end) = window_end {
        row.set("windowEndDate", stamp(end));
    }
    if let Some(slot) = slot {
        row.set("slotKey", Value::string(slot));
    }
    row.create(facade)
}

/// Render the pinned prompt. Only `{{field}}` placeholders of enrolled fields render; text values go in as text,
/// other values as compact JSON. Any other `{{…}}` stays as written.
#[must_use]
pub fn render(template: &str, fields: &serde_json::Map<String, serde_json::Value>) -> String {
    let mut out = template.to_string();
    for (name, value) in fields {
        let text = value.as_str().map_or_else(|| json_text(value), str::to_string);
        out = out.replace(&format!("{{{{{name}}}}}"), &text);
    }
    out
}

/// Deliveries of the owner's task, newest first, without request credentials or bodies.
///
/// # Errors
///
/// A storage failure.
pub fn deliveries(
    facade: &EntityFacade,
    user: &str,
    trigger_id: &str,
) -> Result<Result<Vec<serde_json::Value>, Refusal>, Error> {
    let Some(trigger) = facade
        .find(TRIGGER)?
        .eq("triggerId", Value::string(trigger_id))
        .disable_authz()
        .one()?
    else {
        return Ok(Err(Refusal::NotFound));
    };
    if text_of(&trigger, "createdByUserId").as_deref() != Some(user) {
        return Ok(Err(Refusal::NotOwner));
    }
    let rows = facade
        .find(DELIVERY)?
        .eq("triggerId", Value::string(trigger_id))
        .condition(Condition::is_not_null("outcomeEnumId"))
        .order_by("receivedDate", true)
        .disable_authz()
        .list()?
        .into_values();
    Ok(Ok(rows
        .iter()
        .map(|d| {
            json!({
                "deliveryId": text_of(d, "deliveryId"),
                "receivedAt": millis_of(d, "receivedDate"),
                "outcome": text_of(d, "outcomeEnumId"),
                "signatureVerified": text_of(d, "signatureVerified").as_deref() == Some("Y"),
                "missingFields": text_of(d, "missingFields").as_deref() == Some("Y"),
                "bodyBytes": int_of(d, "bodyBytes"),
            })
        })
        .collect()))
}
