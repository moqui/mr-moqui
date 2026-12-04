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

//! The module's passkey calls (plans/archive/Autofill-Tools.md §3.13, AT8; [`crate::passkey`]): the private key is made and
//! used here, and never answered.
//!
//! - `passkey_create`: a new `passkey` item of the vault for a relying party and a user: its body sealed (the key in it
//!   wrapped), its item key wrapped, and what WebAuthn answers the page (the credential id, the `none` attestation
//!   object, the authenticator data).
//! - `passkey_assert`: an assertion by an item's key for a relying party id, which must be the item's own: the
//!   authenticator data and the signature over it and the client data's hash, with the credential id and user handle.
//!
//! Both set the authenticator data's user-verified flag only when the caller says it verified the person at this use
//! (`user_verified`, [`passkey::flags`]); the user-present flag is always set, since the module is called only on the
//! person's pick.

use serde_json::{json, Value};

use super::shapes::{bytes_of, label_of, scrub, str_of, u64_of};
use super::Session;
use crate::passkey::{self, base64url, from_base64url, KEY_FIELD, PASSKEY_TYPE};
use crate::rng::Rng;
use crate::text::{hex, unhex};
use crate::vault::{self, ItemRef};
use crate::Error;

/// The longest relying party id, user name or display name taken.
const TEXT_MAX: usize = 256;

/// The websites of a new passkey: its relying party's, and the app it is made for (`app_uri`), which must be an
/// `androidapp://` URI of one line.
fn uris_of(rp_id: &str, args: &Value) -> Result<Value, Error> {
    let mut uris = vec![json!(format!("https://{rp_id}"))];
    if let Some(app) = args.get("app_uri").and_then(Value::as_str) {
        let valid = app.starts_with("androidapp://")
            && app.len() <= TEXT_MAX
            && !app.chars().any(|ch| ch.is_control() || ch.is_whitespace());
        if !valid {
            return Err(Error::Format("a passkey's app is an androidapp:// URI"));
        }
        uris.push(json!(app));
    }
    Ok(Value::Array(uris))
}

/// Whether the caller verified the person at this use (`user_verified: true`); absent is not.
fn user_verified(args: &Value) -> bool {
    args.get("user_verified").and_then(Value::as_bool).unwrap_or(false)
}

fn text_of<'a>(args: &'a Value, name: &'static str) -> Result<&'a str, Error> {
    let text = str_of(args, name)?;
    if text.len() > TEXT_MAX || text.chars().any(char::is_control) {
        return Err(Error::Format("a passkey's names are one line of at most 256 bytes"));
    }
    Ok(text)
}

impl Session {
    /// `passkey_create`: `{vault_id, item_id, key_version, rp_id, user_handle (base64url), user_name,
    /// user_display_name, user_verified, app_uri}`: `app_uri`, when given, an Android app's
    /// `androidapp://<package>#sha256=<fingerprint>` the passkey is made for, kept among its websites so the app stays
    /// associated with it (crates/moqui-mobile/src/passkey.rs).
    pub(super) fn passkey_create(&self, args: &Value, rng: &mut dyn Rng) -> Result<Value, Error> {
        let item = ItemRef {
            vault_id: str_of(args, "vault_id")?,
            item_id: str_of(args, "item_id")?,
            key_version: u64_of(args, "key_version")?,
            label: None,
        };
        let rp_id = text_of(args, "rp_id")?;
        if rp_id.is_empty() {
            return Err(Error::Format("a passkey names its relying party"));
        }
        let user_handle = str_of(args, "user_handle")?;
        let handle = from_base64url(user_handle).ok_or(Error::Format("the user handle is base64url"))?;
        if handle.is_empty() || handle.len() > 64 {
            return Err(Error::Format("a user handle is 1 to 64 bytes"));
        }
        let user_name = text_of(args, "user_name")?;
        let display = args
            .get("user_display_name")
            .and_then(Value::as_str)
            .unwrap_or(user_name);
        let display = if display.len() > TEXT_MAX || display.chars().any(char::is_control) {
            user_name
        } else {
            display
        };
        let vault_key = self.vault_key(item.vault_id, item.key_version)?;
        let item_key = vault::new_item_key(rng);
        let wrapped_item_key = vault::wrap_item_key(vault_key, &item_key, item, rng);
        let created = passkey::create(&item_key, item, rp_id, user_verified(args), rng);
        let name = if user_name.is_empty() {
            rp_id.to_string()
        } else {
            format!("{rp_id} ({user_name})")
        };
        let body = json!({ "v": 1, "type": PASSKEY_TYPE, "name": name,
            "fields": { "rpId": rp_id, "userName": user_name, "userDisplayName": display,
                        "credentialId": base64url(&created.credential_id), "userHandle": base64url(&handle),
                        KEY_FIELD: hex(&created.wrapped_key) },
            "uris": uris_of(rp_id, args)? })
        .to_string();
        let sealed = vault::seal_item_body(&item_key, item, body.as_bytes(), rng)?;
        Ok(json!({
            "wrapped_item_key": hex(&wrapped_item_key), "sealed_body": hex(&sealed),
            "credential_id": base64url(&created.credential_id),
            "attestation_object": base64url(&created.attestation_object),
            "authenticator_data": base64url(&created.authenticator_data),
            "public_key": base64url(&created.cose_key),
            "public_key_spki": base64url(&created.spki),
        }))
    }

    /// `passkey_assert`: an item's arguments (as `item_open` takes them), `rp_id`, `client_data_hash` (hex, 32
    /// bytes) and `user_verified`. Refused for an item that is no passkey, or a relying party id that is not the item's.
    pub(super) fn passkey_assert(&self, args: &Value) -> Result<Value, Error> {
        let item = ItemRef {
            vault_id: str_of(args, "vault_id")?,
            item_id: str_of(args, "item_id")?,
            key_version: u64_of(args, "key_version")?,
            label: label_of(args)?,
        };
        let vault_key = self.vault_key(item.vault_id, item.key_version)?;
        let item_key = vault::unwrap_item_key(vault_key, &bytes_of(args, "wrapped_item_key")?, item)?;
        let body = vault::open_item_body(&item_key, item, &bytes_of(args, "sealed_body")?)?;
        let mut parsed: Value = serde_json::from_slice(&body).map_err(|_| Error::Format("a body is UTF-8 JSON"))?;
        let answer = (|| {
            if parsed.get("type").and_then(Value::as_str) != Some(PASSKEY_TYPE) {
                return Err(Error::Refused("the item is not a passkey"));
            }
            let fields = &parsed["fields"];
            let rp_id = str_of(args, "rp_id")?;
            if fields.get("rpId").and_then(Value::as_str) != Some(rp_id) {
                return Err(Error::Refused("the passkey is not for that relying party"));
            }
            let wrapped = unhex(fields.get(KEY_FIELD).and_then(Value::as_str).unwrap_or(""))?;
            let hash = unhex(str_of(args, "client_data_hash")?)?;
            let asserted = passkey::assert(&item_key, item, &wrapped, rp_id, &hash, user_verified(args))?;
            Ok(json!({
                "authenticator_data": base64url(&asserted.authenticator_data),
                "signature": base64url(&asserted.signature),
                "credential_id": fields.get("credentialId").cloned().unwrap_or(Value::Null),
                "user_handle": fields.get("userHandle").cloned().unwrap_or(Value::Null),
            }))
        })();
        scrub(&mut parsed);
        answer
    }
}

/// A passkey body's wrapped key moved to a new item key (item_seal's first write after a key-version change): the
/// body as given, its key rewrapped from `old` to `new`; any other body as it is.
pub(super) fn rewrapped_body(
    body: &str,
    old: Option<&crate::Key32>,
    new: &crate::Key32,
    item: ItemRef,
    rng: &mut dyn Rng,
) -> Result<Option<String>, Error> {
    let mut parsed: Value = match serde_json::from_str(body) {
        Ok(parsed) => parsed,
        Err(_) => return Ok(None),
    };
    if parsed.get("type").and_then(Value::as_str) != Some(PASSKEY_TYPE) {
        return Ok(None);
    }
    let Some(wrapped) = parsed["fields"]
        .get(KEY_FIELD)
        .and_then(Value::as_str)
        .map(str::to_string)
    else {
        return Ok(None);
    };
    let old = old.ok_or(Error::Refused("a passkey's key moves only from its own item key"))?;
    let moved = passkey::rewrap(old, new, item, &unhex(&wrapped)?, rng)?;
    parsed["fields"][KEY_FIELD] = Value::String(hex(&moved));
    let out = parsed.to_string();
    scrub(&mut parsed);
    Ok(Some(out))
}
