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

//! The Android Credential Manager provider's native half (plans/archive/Autofill-Tools.md §3.12, §3.13; Android 14 and
//! later): the Kotlin `MoquiCredentialProviderService` and `CredentialActivity` hand each request here as JSON (the
//! calling app's package and the SHA-256 of its signing certificates, the origin a privileged browser set, its
//! clientDataHash, and the WebAuthn request JSON), and the vault's passwords and passkeys are answered through the
//! current account's host vault session, as the autofill service's are ([`crate::autofill`]).
//!
//! Who asks ([`Caller`]):
//! - **A browser** names the page's origin. Its origin is taken only when the browser is on
//!   [`moqui_vault::fill::app::KNOWN_BROWSERS`] by its package and a release signature: the Kotlin passes that list to
//!   Android's `CallingAppInfo.getOrigin` as the privileged allowlist ([`allowlist`]), and Rust checks the caller
//!   against it again ([`moqui_vault::fill::app::known_browser`]); an app that set an origin and is not on the list is
//!   refused, never taken as an app. The relying party id must be one the origin may use
//!   ([`moqui_vault::fill::rp_id_valid`]: the host or a parent that is not a public suffix, https or localhost). The
//!   browser's clientDataHash is what the passkey signs; the client data JSON answered with it is a placeholder the
//!   browser replaces with its own.
//! - **An app**'s origin is `android:apk-key-hash:<base64url SHA-256 of its current signer>`, and the client data is
//!   always made here with that origin (an app's own clientDataHash is ignored: it could hash any origin). Whether the
//!   app speaks for the relying party is Digital Asset Links' question (the site's `assetlinks.json`), which needs a
//!   fetch from the site; the provider makes none, so a passkey for an app is refused unless an item of the passkey's
//!   own vault (the vault it is in, or the one it is made in) already names both the app
//!   (`androidapp://<package>#sha256=<fingerprint>`, as the autofill's "Add this app" writes it) and a website the
//!   relying party id covers ([`app_associated`]): one vault's item never lets an app use another vault's passkeys.
//!
//! The authenticator data says the user was verified only when the Kotlin verified the person at this use
//! (`userVerified`: the vault opened from device memory in this activity, or a biometric or the lock screen asked
//! before the passkey is used, which it asks unless the site's `userVerification` is `discouraged`); the person's pick
//! in the OS's sheet is the user's presence.
//!
//! The answers are the WebAuthn JSON the desktop's web tabs build (`crates/moqui-desktop/src/browser/passkey.rs`):
//! base64url fields, the `none` attestation. A password is the autofill's (`autofill::matches`, `autofill::values`),
//! by the same rules. The uses of a shared vault's items are recorded by the host (`record#VaultItemUse`), never a
//! personal vault's.

// The provider is Android's; its rules are tested on the desktop.
#![cfg_attr(not(target_os = "android"), allow(dead_code))]

use moqui_client::app::Client;
use moqui_client::vault::host::{HostItem, PasskeyUser};
use moqui_vault::fill::app::{self as fill_app, KNOWN_BROWSERS};
use moqui_vault::fill::{self, site, Match, Site};
use moqui_vault::passkey::{base64url, client_data, from_base64url};
use serde_json::{json, Value};

use crate::autofill;

/// The most certificates a request names (an app signed with rotation history has a few).
const CERTIFICATES_MAX: usize = 8;
/// The longest challenge, in bytes (WebAuthn's are 16 to 64).
const CHALLENGE_MAX: usize = 1024;
/// The longest credential id, in bytes (WebAuthn allows 1023; the vault's are 16).
const CREDENTIAL_ID_MAX: usize = 1023;
/// The most credential ids an allow or exclude list is read for.
const IDS_MAX: usize = 64;
/// The longest user handle, in bytes (WebAuthn's limit).
const USER_HANDLE_MAX: usize = 64;
/// The longest user name or display name, in bytes (the vault module's limit).
const TEXT_MAX: usize = 256;

/// The WebAuthn errors a refusal is answered as (the Kotlin's `DomError` of each).
pub(crate) const SECURITY: &str = "SecurityError";
pub(crate) const NOT_ALLOWED: &str = "NotAllowedError";
pub(crate) const INVALID_STATE: &str = "InvalidStateError";
pub(crate) const NOT_SUPPORTED: &str = "NotSupportedError";

/// A refused request: the WebAuthn error the caller gets, and what the person is told.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refused {
    pub(crate) dom: &'static str,
    pub(crate) message: String,
}

impl Refused {
    fn new(dom: &'static str, message: impl Into<String>) -> Refused {
        Refused {
            dom,
            message: message.into(),
        }
    }

    pub(crate) fn to_json(&self) -> Value {
        json!({ "error": self.message, "domError": self.dom })
    }
}

impl From<String> for Refused {
    fn from(message: String) -> Refused {
        Refused::new(NOT_ALLOWED, message)
    }
}

/// Where a request comes from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Origin {
    /// A page a known browser shows, by the origin the browser set.
    Web(Site),
    /// An app: `android:apk-key-hash:<base64url SHA-256 of its current signer>`.
    App(String),
}

/// The app that asks, as Android names it to the provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Caller {
    pub(crate) package: String,
    /// The SHA-256 of its signing certificates, lower-case hex, its current signer first.
    pub(crate) certificates: Vec<String>,
    pub(crate) origin: Origin,
    /// A known browser's hash of its own client data (hex), which the passkey signs; never an app's.
    pub(crate) client_data_hash: Option<String>,
}

const NOT_A_BROWSER: &str = "This app names a website, but it is not a browser MR Moqui knows: the request is refused";

impl Caller {
    /// The caller of the Kotlin's JSON `{package, certificates: [hex], origin, originRefused, clientDataHash}`:
    /// `origin` only when Android's `getOrigin` gave it against [`allowlist`], `originRefused` when the app set one
    /// and is not on that list.
    pub(crate) fn of(json: &Value) -> Result<Caller, Refused> {
        let package = json["package"].as_str().unwrap_or("").trim().to_string();
        if !fill_app::valid_package(&package) {
            return Err(Refused::new(SECURITY, "Not an app Android names"));
        }
        let certificates: Vec<String> = json["certificates"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|cert| cert.as_str().and_then(fill_app::fingerprint))
            .take(CERTIFICATES_MAX)
            .collect();
        if certificates.is_empty() {
            return Err(Refused::new(SECURITY, "The app has no signature"));
        }
        if json["originRefused"] == json!(true) {
            return Err(Refused::new(SECURITY, NOT_A_BROWSER));
        }
        let origin = json["origin"]
            .as_str()
            .map(str::trim)
            .filter(|origin| !origin.is_empty());
        let Some(origin) = origin else {
            let origin =
                apk_key_hash(&certificates[0]).ok_or_else(|| Refused::new(SECURITY, "The app has no signature"))?;
            return Ok(Caller {
                package,
                certificates,
                origin: Origin::App(origin),
                client_data_hash: None,
            });
        };
        if !fill_app::known_browser(&package, &certificates) {
            return Err(Refused::new(SECURITY, NOT_A_BROWSER));
        }
        let site =
            web_origin(origin).ok_or_else(|| Refused::new(SECURITY, "The browser named an origin that is not one"))?;
        let client_data_hash = match json["clientDataHash"].as_str() {
            None | Some("") => None,
            Some(hash) => Some(
                fill_app::fingerprint(hash)
                    .ok_or_else(|| Refused::new(SECURITY, "The browser's client data hash is not a SHA-256"))?,
            ),
        };
        Ok(Caller {
            package,
            certificates,
            origin: Origin::Web(site),
            client_data_hash,
        })
    }

    /// The origin the client data names.
    pub(crate) fn origin(&self) -> String {
        match &self.origin {
            Origin::Web(site) => site.origin(),
            Origin::App(origin) => origin.clone(),
        }
    }

    /// An app's `androidapp://<package>#sha256=<current signer>`, kept on a passkey made for it so the passkey stays
    /// associated with the app if the sign-in that named it goes; none for a browser's page.
    pub(crate) fn app_uri(&self) -> Option<String> {
        match &self.origin {
            Origin::Web(_) => None,
            Origin::App(_) => fill_app::app_uri(&self.package, self.certificates.first()?),
        }
    }

    /// The relying party id a request that names none is for: a page's host; none for an app.
    pub(crate) fn default_rp_id(&self) -> Option<String> {
        match &self.origin {
            Origin::Web(site) => Some(site.host.clone()),
            Origin::App(_) => None,
        }
    }

    /// The autofill's request of this caller, for its passwords (the same rules as the autofill service: a site only
    /// from a known browser, an app by its package and signature).
    pub(crate) fn fill_request(&self) -> autofill::Request {
        let (web_domain, web_scheme) = match &self.origin {
            Origin::Web(site) => (Some(site.host.clone()), Some(site.scheme.clone())),
            Origin::App(_) => (None, None),
        };
        autofill::Request {
            package: self.package.clone(),
            certificates: self.certificates.clone(),
            web: web_domain.is_some(),
            web_domain,
            web_scheme,
        }
    }

    /// The request Rust's autofill save reads (`Native.autofillSave`) for a password the caller asks to save.
    pub(crate) fn save_request(&self) -> Value {
        let request = self.fill_request();
        json!({ "package": request.package, "certificates": request.certificates,
                "web": request.web, "webDomain": request.web_domain, "webScheme": request.web_scheme })
    }

    /// Whether this caller may use a passkey of the relying party id `rp_id` in the vault `vault_id`: a browser's
    /// page by WebAuthn's rule against its origin; an app only when an item of that vault (among `items`) names it for
    /// the relying party ([`app_associated`]).
    pub(crate) fn rp_allowed_in(&self, rp_id: &str, items: &[HostItem], vault_id: &str) -> Result<(), Refused> {
        let of_vault: Vec<HostItem> = items.iter().filter(|item| item.vault_id == vault_id).cloned().collect();
        self.rp_allowed(rp_id, &of_vault)
    }

    /// Whether this caller may use the relying party id `rp_id`: a browser's page by WebAuthn's rule against its
    /// origin; an app only when an item of `items` (one vault's: [`Self::rp_allowed_in`]) names it for the relying
    /// party ([`app_associated`]).
    pub(crate) fn rp_allowed(&self, rp_id: &str, items: &[HostItem]) -> Result<(), Refused> {
        match &self.origin {
            Origin::Web(site) => {
                if fill::rp_id_valid(&site.origin(), rp_id) {
                    Ok(())
                } else {
                    Err(Refused::new(
                        SECURITY,
                        format!("{} may not use a passkey of {rp_id}", site.origin()),
                    ))
                }
            }
            Origin::App(_) => {
                if app_associated(&self.package, &self.certificates, rp_id, items) {
                    Ok(())
                } else {
                    Err(Refused::new(
                        SECURITY,
                        format!(
                            "No sign-in in this vault names this app for {rp_id}: add the app to that site's sign-in \
                             in the vault first (MR Moqui does not ask the site whether the app is its own)"
                        ),
                    ))
                }
            }
        }
    }
}

/// A browser's origin, `scheme://host[:port]` with no path, user or query: http or https.
fn web_origin(text: &str) -> Option<Site> {
    let text = text.trim().trim_end_matches('/');
    if text.contains('@') {
        return None;
    }
    let (site, path) = site::parse(text)?;
    (path == "/" && (site.scheme == "https" || site.scheme == "http")).then_some(site)
}

/// An app's WebAuthn origin, `android:apk-key-hash:<base64url SHA-256 of its signing certificate>` (no padding),
/// from the certificate's SHA-256 in hex.
pub(crate) fn apk_key_hash(certificate: &str) -> Option<String> {
    let hex = fill_app::fingerprint(certificate)?;
    let bytes = moqui_vault::text::unhex(&hex).ok()?;
    Some(format!("android:apk-key-hash:{}", base64url(&bytes)))
}

/// Whether one item of `items` (the passkey's own vault's, the passkey item itself among them) names both the app
/// `package` signed by one of `certificates` (an `androidapp://<package>#sha256=<fingerprint>` URI) and a website the
/// relying party id `rp_id` covers: the person's own word that the app is the site's, in place of the Digital Asset
/// Links fetch the provider does not make.
pub(crate) fn app_associated(package: &str, certificates: &[String], rp_id: &str, items: &[HostItem]) -> bool {
    items.iter().filter(|item| !item.operational).any(|item| {
        item.uris
            .iter()
            .any(|uri| fill_app::app_matches(uri, package, certificates))
            && item.uris.iter().any(|uri| {
                uri.mode != Match::Never
                    && !uri.uri.trim().starts_with(fill_app::APP_SCHEME)
                    && site::parse_item(&uri.uri).is_some_and(|(site, _)| fill::rp_id_valid(&site.origin(), rp_id))
            })
    })
}

/// The privileged allowlist Android's `CallingAppInfo.getOrigin` takes, in the format of Google's list
/// (gstatic.com/gpm-passkeys-privileged-apps/apps.json): the known browsers and their release signatures.
pub(crate) fn allowlist() -> String {
    let apps: Vec<Value> = KNOWN_BROWSERS
        .iter()
        .map(|browser| {
            let signatures: Vec<Value> = browser
                .signatures
                .iter()
                .map(|signature| json!({ "build": "release", "cert_fingerprint_sha256": signature }))
                .collect();
            json!({ "type": "android", "info": { "package_name": browser.package, "signatures": signatures } })
        })
        .collect();
    json!({ "apps": apps }).to_string()
}

/// Bytes of base64url (padded or not) of 1 to `max` bytes, as canonical base64url (no padding).
fn b64_field(value: &Value, max: usize) -> Option<String> {
    let bytes = from_base64url(value.as_str()?.trim())?;
    (!bytes.is_empty() && bytes.len() <= max).then(|| base64url(&bytes))
}

/// The credential ids of a list of `{id}` (an allow or exclude list), canonical base64url.
fn credential_ids(list: &Value) -> Vec<String> {
    list.as_array()
        .map(Vec::as_slice)
        .unwrap_or_default()
        .iter()
        .filter_map(|credential| b64_field(&credential["id"], CREDENTIAL_ID_MAX))
        .take(IDS_MAX)
        .collect()
}

/// A relying party id as WebAuthn names one: an ASCII host.
fn rp_id_of(named: Option<&str>, default_rp: Option<&str>) -> Result<String, Refused> {
    named
        .map(str::trim)
        .filter(|rp| !rp.is_empty())
        .or(default_rp)
        .and_then(site::ascii_host)
        .ok_or_else(|| Refused::new(SECURITY, "The request names no relying party"))
}

fn challenge_of(json: &Value) -> Result<String, Refused> {
    b64_field(&json["challenge"], CHALLENGE_MAX)
        .ok_or_else(|| Refused::new(NOT_ALLOWED, "The request has no challenge"))
}

fn parse(request_json: &str) -> Result<Value, Refused> {
    serde_json::from_str::<Value>(request_json)
        .ok()
        .filter(Value::is_object)
        .ok_or_else(|| Refused::new(NOT_ALLOWED, "The request is not WebAuthn's JSON"))
}

/// A sign-in's request (`PublicKeyCredentialRequestOptionsJSON`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct GetOptions {
    pub(crate) rp_id: String,
    pub(crate) challenge: String,
    pub(crate) allow: Vec<String>,
}

impl GetOptions {
    /// The options of `request_json`, its relying party `default_rp` when it names none (a browser's page host).
    pub(crate) fn of(request_json: &str, default_rp: Option<&str>) -> Result<GetOptions, Refused> {
        let json = parse(request_json)?;
        Ok(GetOptions {
            rp_id: rp_id_of(json["rpId"].as_str(), default_rp)?,
            challenge: challenge_of(&json)?,
            allow: credential_ids(&json["allowCredentials"]),
        })
    }
}

/// A new passkey's request (`PublicKeyCredentialCreationOptionsJSON`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CreateOptions {
    pub(crate) rp_id: String,
    pub(crate) challenge: String,
    pub(crate) user_handle: String,
    pub(crate) user_name: String,
    pub(crate) user_display_name: String,
    pub(crate) exclude: Vec<String>,
    /// The site asked for `credProps` (whether the credential is discoverable: a vault's passkey is).
    pub(crate) cred_props: bool,
}

impl CreateOptions {
    /// The options of `request_json`, its relying party `default_rp` when `rp.id` is absent. Refused unless it allows
    /// ES256 (the vault makes P-256 keys only), and without a user handle of 1 to 64 bytes.
    pub(crate) fn of(request_json: &str, default_rp: Option<&str>) -> Result<CreateOptions, Refused> {
        let json = parse(request_json)?;
        let es256 = json["pubKeyCredParams"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .any(|param| param["alg"] == json!(-7) && param["type"].as_str().unwrap_or("public-key") == "public-key");
        if !es256 {
            return Err(Refused::new(
                NOT_SUPPORTED,
                "The site does not take an ES256 passkey, the only kind the vault makes",
            ));
        }
        let user = &json["user"];
        let user_handle = b64_field(&user["id"], USER_HANDLE_MAX)
            .ok_or_else(|| Refused::new(NOT_ALLOWED, "The request names no user handle of 1 to 64 bytes"))?;
        let text = |value: &Value| -> String {
            let text: String = value
                .as_str()
                .unwrap_or("")
                .chars()
                .filter(|ch| !ch.is_control())
                .collect();
            let mut text = text.trim().to_string();
            while text.len() > TEXT_MAX {
                text.pop();
            }
            text
        };
        let user_name = text(&user["name"]);
        let display = text(&user["displayName"]);
        Ok(CreateOptions {
            rp_id: rp_id_of(json["rp"]["id"].as_str(), default_rp)?,
            challenge: challenge_of(&json)?,
            user_display_name: if display.is_empty() { user_name.clone() } else { display },
            user_name,
            user_handle,
            exclude: credential_ids(&json["excludeCredentials"]),
            cred_props: json["extensions"]["credProps"] == json!(true),
        })
    }
}

/// The client data of a request (`webauthn.create` or `webauthn.get`) and the hash (hex) the passkey signs: made here
/// with the caller's origin, or, for a known browser that gave its own hash, that hash, the JSON then a placeholder
/// the browser replaces with its own.
pub(crate) fn client_data_for(caller: &Caller, kind: &str, challenge: &str) -> (String, String) {
    let (json, hash) = client_data(kind, challenge, &caller.origin());
    let hash = caller
        .client_data_hash
        .clone()
        .unwrap_or_else(|| moqui_vault::text::hex(&hash));
    (json, hash)
}

/// The registration response (`RegistrationResponseJSON`) of a passkey the host made (`host_passkey_create`'s
/// answer), as the desktop's web tabs answer one.
pub(crate) fn registration_json(made: &Value, client_json: &str, cred_props: bool) -> Value {
    let extensions = if cred_props {
        json!({ "credProps": { "rk": true } })
    } else {
        json!({})
    };
    json!({
        "id": made["credential_id"], "rawId": made["credential_id"], "type": "public-key",
        "authenticatorAttachment": "platform",
        "response": {
            "clientDataJSON": base64url(client_json.as_bytes()),
            "attestationObject": made["attestation_object"],
            "authenticatorData": made["authenticator_data"],
            "publicKey": made["public_key_spki"],
            "publicKeyAlgorithm": -7,
            "transports": ["internal", "hybrid"],
        },
        "clientExtensionResults": extensions,
    })
}

/// The authentication response (`AuthenticationResponseJSON`) of an assertion the host signed
/// (`host_passkey_assert`'s answer).
pub(crate) fn assertion_json(signed: &Value, client_json: &str) -> Value {
    json!({
        "id": signed["credential_id"], "rawId": signed["credential_id"], "type": "public-key",
        "authenticatorAttachment": "platform",
        "response": {
            "clientDataJSON": base64url(client_json.as_bytes()),
            "authenticatorData": signed["authenticator_data"],
            "signature": signed["signature"],
            "userHandle": signed["user_handle"],
        },
        "clientExtensionResults": {},
    })
}

/// The current account and whether its host session is open: `Err` with the answer to give when it is not signed in.
fn open_session(core: &Client) -> Result<(String, bool), Value> {
    let Ok((account, rest)) = autofill::session(core) else {
        return Err(json!({ "signedIn": false, "items": [] }));
    };
    if core.vault().host_status(&account)["open"] == json!(true) {
        // a passkey or a vault made on another device or page since the session read its list
        autofill::refresh(core, &account, rest);
    }
    // read after the refresh: a lock while it read leaves it locked, and the query offers the unlock
    let open = core.vault().host_status(&account)["open"] == json!(true);
    Ok((account, open))
}

/// The passkeys for a sign-in's request (the query phase): locked, or each passkey of its relying party (and of its
/// allow list when it has one), with what the sheet shows. With no caller (Android gave the query none) the relying
/// party is the request's own, and the caller is checked at the pick.
pub(crate) fn passkeys(core: &Client, caller: Option<&Caller>, request_json: &str) -> Result<Value, Refused> {
    let (account, open) = match open_session(core) {
        Ok(found) => found,
        Err(answer) => return Ok(answer),
    };
    if !open {
        return Ok(json!({ "signedIn": true, "locked": true, "items": [] }));
    }
    let options = GetOptions::of(request_json, caller.and_then(Caller::default_rp_id).as_deref())?;
    let vaults = core.vault();
    let all = vaults.host_items(&account);
    // a browser's page by its origin
    if let Some(page) = caller.filter(|caller| matches!(caller.origin, Origin::Web(_))) {
        page.rp_allowed(&options.rp_id, &[])?;
    }
    let items: Vec<Value> = vaults
        .host_passkeys(&account, &options.rp_id, &options.allow)
        .iter()
        // an app's: only the passkeys of a vault that names the app for the site
        .filter(|item| caller.is_none_or(|caller| caller.rp_allowed_in(&options.rp_id, &all, &item.vault_id).is_ok()))
        .map(|item| {
            json!({ "vaultId": item.vault_id, "itemId": item.item_id, "name": item.name,
                    "username": item.shown["userName"], "displayName": item.shown["userDisplayName"] })
        })
        .collect();
    Ok(json!({ "signedIn": true, "locked": false, "rpId": options.rp_id, "items": items }))
}

/// Where a new passkey (with `request_json`) or password (without) may go (the query phase): locked, or the open
/// vaults, after the caller and the relying party are checked and no passkey of the exclude list is already there.
pub(crate) fn create_begin(core: &Client, caller: Option<&Caller>, request_json: &str) -> Result<Value, Refused> {
    let (account, open) = match open_session(core) {
        Ok(found) => found,
        Err(answer) => return Ok(answer),
    };
    if !open {
        return Ok(json!({ "signedIn": true, "locked": true, "vaults": [] }));
    }
    let vaults = core.vault();
    let mut open_vaults = autofill::open_vaults(&vaults.host_status(&account));
    if !request_json.is_empty() {
        let options = CreateOptions::of(request_json, caller.and_then(Caller::default_rp_id).as_deref())?;
        if let Some(caller) = caller {
            // a browser's page by its origin; an app's only into a vault that names the app for the site
            let all = vaults.host_items(&account);
            let mut refused = None;
            open_vaults.retain(|vault| {
                let vault_id = vault["vaultId"].as_str().unwrap_or("");
                match caller.rp_allowed_in(&options.rp_id, &all, vault_id) {
                    Ok(()) => true,
                    Err(err) => {
                        refused = Some(err);
                        false
                    }
                }
            });
            if let (true, Some(refused)) = (open_vaults.is_empty(), refused) {
                return Err(refused);
            }
        }
        excluded(core, &account, &options)?;
    }
    Ok(json!({ "signedIn": true, "locked": false, "vaults": open_vaults }))
}

fn excluded(core: &Client, account: &str, options: &CreateOptions) -> Result<(), Refused> {
    if !options.exclude.is_empty()
        && !core
            .vault()
            .host_passkeys(account, &options.rp_id, &options.exclude)
            .is_empty()
    {
        return Err(Refused::new(
            INVALID_STATE,
            format!("Your vault already has a passkey of yours for {}", options.rp_id),
        ));
    }
    Ok(())
}

/// The passkey `item_id` of `vault_id` signs the caller's sign-in request (the person's pick): the caller and the
/// relying party checked again (an app's in that vault), the passkey one of the request's, its use recorded for a
/// vault others hold; the user verified only when `user_verified`.
pub(crate) fn assert(
    core: &Client,
    caller: &Caller,
    request_json: &str,
    vault_id: &str,
    item_id: &str,
    user_verified: bool,
) -> Result<Value, Refused> {
    let options = GetOptions::of(request_json, caller.default_rp_id().as_deref())?;
    let (account, rest) = autofill::session(core)?;
    let vaults = core.vault();
    if vaults.host_status(&account)["open"] != json!(true) {
        return Err(Refused::new(NOT_ALLOWED, "The vault is locked"));
    }
    caller.rp_allowed_in(&options.rp_id, &vaults.host_items(&account), vault_id)?;
    vaults
        .host_passkeys(&account, &options.rp_id, &options.allow)
        .iter()
        .find(|item| item.vault_id == vault_id && item.item_id == item_id)
        .ok_or_else(|| Refused::new(NOT_ALLOWED, "That passkey is not for this request"))?;
    let (client_json, hash) = client_data_for(caller, "webauthn.get", &options.challenge);
    let signed =
        vaults.host_passkey_assert(&account, &rest, vault_id, item_id, &options.rp_id, &hash, user_verified)?;
    Ok(json!({ "response": assertion_json(&signed, &client_json) }))
}

/// A new passkey in `vault_id` for the caller's request (the person's pick): the caller, the relying party (an
/// app's in that vault) and the exclude list checked again, made in the vault module and kept on the server; the user
/// verified only when `user_verified`.
pub(crate) fn register(
    core: &Client,
    caller: &Caller,
    request_json: &str,
    vault_id: &str,
    user_verified: bool,
) -> Result<Value, Refused> {
    let options = CreateOptions::of(request_json, caller.default_rp_id().as_deref())?;
    let (account, rest) = autofill::session(core)?;
    let vaults = core.vault();
    if vaults.host_status(&account)["open"] != json!(true) {
        return Err(Refused::new(NOT_ALLOWED, "The vault is locked"));
    }
    caller.rp_allowed_in(&options.rp_id, &vaults.host_items(&account), vault_id)?;
    excluded(core, &account, &options)?;
    let (client_json, _) = client_data_for(caller, "webauthn.create", &options.challenge);
    let user = PasskeyUser {
        handle: options.user_handle.clone(),
        name: options.user_name.clone(),
        display_name: options.user_display_name.clone(),
    };
    let made = vaults.host_passkey_create(
        &account,
        &rest,
        vault_id,
        &options.rp_id,
        &user,
        user_verified,
        caller.app_uri().as_deref(),
    )?;
    Ok(json!({ "response": registration_json(&made, &client_json, options.cred_props) }))
}

/// The provider's call `op` with the Kotlin's request JSON (`{package, certificates, origin, originRefused,
/// clientDataHash, requestJson, userVerified}`, no package when Android gave the query no calling app) and an item:
/// `unlock` (`autofill::unlock`: `unlocked` when its restore opened the vault, the person verified by device memory's
/// prompt),
/// `passwords` and `passkeys` (the query phase's entries), `createBegin` (where a new one may go), `password` (a
/// pick's username and password), `assert`, `register`, `saveRequest` (the autofill save's request for a password).
/// Answers JSON, `{error, domError}` when refused.
pub(crate) fn call(core: &Client, op: &str, request: &str, vault_id: &str, item_id: &str) -> Value {
    let json: Value = serde_json::from_str(request).unwrap_or(Value::Null);
    let caller = json["package"].is_string().then(|| Caller::of(&json));
    let request_json = json["requestJson"].as_str().unwrap_or("");
    let user_verified = json["userVerified"] == json!(true);
    let answer: Result<Value, Refused> = match (op, caller) {
        ("unlock", _) => Ok(autofill::unlock(core)),
        (_, Some(Err(refused))) => Err(refused),
        ("passwords", None) => Ok(json!({ "items": [] })),
        ("passwords", Some(Ok(caller))) => Ok(autofill::matches(core, &caller.fill_request())),
        ("passkeys", caller) => passkeys(core, caller.as_ref().and_then(|c| c.as_ref().ok()), request_json),
        ("createBegin", caller) => create_begin(core, caller.as_ref().and_then(|c| c.as_ref().ok()), request_json),
        ("password", Some(Ok(caller))) => {
            autofill::values(core, &caller.fill_request(), vault_id, item_id).map_err(Refused::from)
        }
        ("assert", Some(Ok(caller))) => assert(core, &caller, request_json, vault_id, item_id, user_verified),
        ("register", Some(Ok(caller))) => register(core, &caller, request_json, vault_id, user_verified),
        ("saveRequest", Some(Ok(caller))) => Ok(caller.save_request()),
        (_, None) => Err(Refused::new(SECURITY, "The request names no calling app")),
        (other, _) => Err(Refused::new(NOT_ALLOWED, format!("no credential call {other}"))),
    };
    answer.unwrap_or_else(|refused| refused.to_json())
}

#[cfg(test)]
#[path = "passkey_tests.rs"]
mod tests;
