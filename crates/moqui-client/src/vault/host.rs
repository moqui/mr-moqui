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

//! The host's vault session (plans/archive/Autofill-Tools.md §3.5): the one no page reaches, for the app's own tools (the
//! quick viewer, a web tab's fill). It is the session of the page [`HOST_PAGE`] in [`Vaults`], so it locks as a
//! page's does (its idle time, the OS's lock and sleep, sign-out, revocation, another account) and keeps the same
//! rollback memory, and device memory opens it as it opens a page's.
//!
//! A page hands its session the item ciphertexts; the host reads them itself, through [`VaultRest`]: HTTP with the
//! account's device key ([`HttpVaultRest`]), or in process for the desktop's node in process, which has no port. It
//! keeps each item's summary (type, name, websites, the unmasked fields; never a secret) while the session is open,
//! and opens one item when a value is asked for. An operational vault's items, where the user has its reveal role,
//! are listed by their clear columns alone (name, type, binding: the server sends no operational body to a list); a
//! value of one is read through the server's reveal, which records it, at the user's pick ([`Vaults::host_reveal`]),
//! and dropped again [`REVEAL_FOR_MS`] after it (AT4).

use moqui_vault::rng::OsRng;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use moqui_vault::fill::{self, Candidate, ItemUri};

use super::server::{answer_of, client, send_keyed, MemoryServer, Registered, ServerError};
#[cfg(test)]
use super::DEFAULT_IDLE_MINUTES;
use super::{now_ms, slot, CallMode, Vaults};

/// The page label of the host's session.
pub const HOST_PAGE: &str = "host";

/// How long an operational item's body, read by a reveal, stays in the session: a fill and its code (the chrome
/// offers the code for two minutes), then it is dropped and a next use reveals again.
pub const REVEAL_FOR_MS: i64 = 120_000;

/// The vault REST (`/rest/s1/vault`) of an account's server, as its device key may call it.
pub trait VaultRest: Send + Sync {
    /// `method` (`GET`, `POST`, `PUT`, `DELETE`) of `path` under `/rest/s1/vault` (`/vaults`), with a JSON body.
    ///
    /// # Errors
    ///
    /// [`ServerError::Revoked`] when the device key is no longer taken, else why the server did not answer.
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError>;

    /// The same with another resource of the server's REST: `path` under `/rest/s1/` (`moqui/wiki/capture`), for the
    /// app's other tools (a capture, plans/archive/Autofill-Tools.md §3.10). None by default.
    ///
    /// # Errors
    ///
    /// As [`Self::send`]; refused by a transport that has none.
    fn send_rest(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        let _ = (body, method);
        Err(ServerError::Refused(format!("no REST request to {path} here")))
    }
}

/// The vault REST over HTTP with the account's device key: the client mode's server, or the desktop's sidecar node.
pub struct HttpVaultRest {
    /// The server's base url.
    pub server: String,
    pub key: Zeroizing<String>,
}

impl HttpVaultRest {
    fn request(&self, method: &str, url: String, body: Option<&Value>) -> Result<Value, ServerError> {
        let http = client()?;
        let request = match method {
            "GET" => http.get(url),
            "POST" => http.post(url),
            "PUT" => http.put(url),
            "DELETE" => http.delete(url),
            other => return Err(ServerError::Refused(format!("no vault request {other}"))),
        };
        let request = match body {
            Some(body) => request
                .header("Content-Type", "application/json")
                .body(body.to_string()),
            None => request,
        };
        send_keyed(request, &self.key)
    }
}

impl VaultRest for HttpVaultRest {
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        self.request(
            method,
            format!("{}/rest/s1/vault{path}", self.server.trim_end_matches('/')),
            body,
        )
    }

    fn send_rest(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        let path = path.trim_start_matches('/');
        self.request(
            method,
            format!("{}/rest/s1/{path}", self.server.trim_end_matches('/')),
            body,
        )
    }
}

/// An answer of a [`VaultRest`] made by hand (the node in process): `status` and the body's text.
///
/// # Errors
///
/// As [`VaultRest::send`].
pub fn answer(status: u16, text: &str) -> Result<Value, ServerError> {
    answer_of(status, serde_json::from_str(text).unwrap_or(Value::Null))
}

/// Device memory's server record over a [`VaultRest`] (`/deviceMemories`), as `RestMemoryServer` keeps it over HTTP.
pub struct RestMemory<'a>(pub &'a dyn VaultRest);

impl MemoryServer for RestMemory<'_> {
    fn register(
        &self,
        memory_id: &str,
        personal_key_id: &str,
        device_name: &str,
        minutes: u32,
    ) -> Result<Registered, ServerError> {
        let body = json!({ "deviceMemoryId": memory_id, "personalKeyId": personal_key_id, "deviceName": device_name,
                           "minutes": minutes });
        let mut answer = self.0.send("POST", "/deviceMemories", Some(&body))?;
        let until = answer["thruStamp"]
            .as_i64()
            .ok_or_else(|| ServerError::Refused("the server did not say when the memory ends".to_string()))?;
        Ok(Registered {
            until,
            secret: super::server::secret_of(&mut answer)?,
        })
    }

    fn check(&self, memory_id: &str) -> Result<Option<moqui_vault::keys::Key32>, ServerError> {
        let mut answer = self
            .0
            .send("GET", &format!("/deviceMemories/{}", segment(memory_id)), None)?;
        if answer["live"].as_bool() != Some(true) {
            return Ok(None);
        }
        super::server::secret_of(&mut answer).map(Some)
    }

    fn forget(&self, memory_id: &str) -> Result<(), ServerError> {
        self.0
            .send("DELETE", &format!("/deviceMemories/{}", segment(memory_id)), None)
            .map(|_| ())
    }
}

/// An id as one path segment.
fn segment(id: &str) -> String {
    url::form_urlencoded::byte_serialize(id.as_bytes()).collect()
}

/// What the host's session holds besides its keys: the personal vaults and the summaries of the open ones' items.
#[derive(Default)]
pub struct Held {
    vaults: Vec<HeldVault>,
    items: Vec<HeldItem>,
    /// When the list was read (epoch millis): [`Vaults::host_refresh`] reads it again past an age.
    loaded: i64,
    /// The load that read it (`Vaults::load_generation`): an older load finishing later does not store over it.
    generation: u64,
}

struct HeldVault {
    id: String,
    name: String,
    /// `VlSharedKey` (opened with the personal key) or `VlSingleSecret` (its own password or generated key).
    lock: String,
    /// `VsPassword` or `VsGenerated`, for a single-secret vault.
    secret_kind: String,
    open: bool,
    /// Its key's current version, which a new item is sealed at.
    key_version: i64,
    /// Someone besides the user holds its key (not a recovery key): its use is recorded (§3.4, D8).
    shared: bool,
    /// Why it did not open, when it did not.
    error: Option<String>,
    /// How many of its items the server gave as an older copy than this app has seen: they are left out.
    older: usize,
}

struct HeldItem {
    vault_id: String,
    /// The module's arguments that name the item: its ids, key version, revision, wrapped key and sealed body (none
    /// for an operational item until it is revealed).
    args: Value,
    /// The module's summary: type, name, uris, tags, the unmasked fields, and the seed's description; an operational
    /// item's clear columns alone until it is revealed.
    summary: Value,
    /// An item of an operational vault: its body only from a reveal.
    operational: bool,
    /// Until when the body a reveal read is kept (an operational item's).
    revealed_until: Option<i64>,
}

/// An item as the host's tools show it: no secret.
#[derive(Clone, Debug, PartialEq)]
pub struct HostItem {
    pub vault_id: String,
    pub item_id: String,
    pub item_type: String,
    pub name: String,
    pub uris: Vec<ItemUri>,
    /// The unmasked fields (a login's username, a contact's name).
    pub shown: Value,
    /// It has a one-time code seed.
    pub has_code: bool,
    /// Someone besides the user holds its vault: a fill or a copy of it is recorded (§3.4); a vault the user holds
    /// alone sends nothing (D8).
    pub shared: bool,
    /// An operational vault's item: its websites and fields are known only after a reveal ([`Vaults::host_reveal`]).
    pub operational: bool,
    /// An operational item whose body a reveal read and the session still holds.
    pub revealed: bool,
}

impl HostItem {
    pub fn to_json(&self) -> Value {
        let uris: Vec<Value> = self
            .uris
            .iter()
            .map(|uri| json!({ "uri": uri.uri, "match": uri.mode.as_str() }))
            .collect();
        json!({ "vaultId": self.vault_id, "itemId": self.item_id, "type": self.item_type, "name": self.name,
                "uris": uris, "shown": self.shown, "hasCode": self.has_code, "shared": self.shared,
                "operational": self.operational, "revealed": self.revealed })
    }
}

impl HeldItem {
    fn view(&self, vaults: &[HeldVault]) -> HostItem {
        let text = |value: &Value| value.as_str().unwrap_or("").to_string();
        HostItem {
            vault_id: self.vault_id.clone(),
            item_id: text(&self.args["item_id"]),
            item_type: text(&self.summary["type"]),
            name: text(&self.summary["name"]),
            uris: fill::item_uris(&self.summary["uris"]),
            shown: if self.summary["fields"].is_object() {
                self.summary["fields"].clone()
            } else {
                json!({})
            },
            has_code: self.summary["otp"].is_object() && self.summary["otp"]["error"].is_null(),
            shared: self.operational || vaults.iter().any(|vault| vault.id == self.vault_id && vault.shared),
            operational: self.operational,
            revealed: self.revealed_until.is_some(),
        }
    }

    /// An operational item's body dropped once its reveal is past, back to its clear columns.
    fn expire(&mut self, now: i64) {
        if self.revealed_until.is_some_and(|until| until <= now) {
            self.revealed_until = None;
            self.args["sealed_body"] = Value::Null;
            self.summary = label_summary(&self.args);
        }
    }
}

/// An operational item's summary from its clear columns (its label): its type and name, no website, no field.
/// A vault's name from its opened header: the `name` of its JSON object, else the header's text (an older page's).
fn header_name(header: &str) -> String {
    match serde_json::from_str::<Value>(header) {
        Ok(Value::Object(fields)) => fields.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
        _ => header.to_string(),
    }
}

fn label_summary(args: &Value) -> Value {
    let label = &args["label"];
    json!({ "type": label["item_type"], "name": label["name"], "binding": label["binding"], "uris": [], "fields": {} })
}

/// The kind of an operational vault (`VkOperational`).
const OPERATIONAL: &str = "VkOperational";
/// The role that may reveal an operational item.
const REVEAL_ROLE: &str = "VrReveal";

const SHARED_KEY: &str = "VlSharedKey";
const SINGLE_SECRET: &str = "VlSingleSecret";

/// The module's arguments that name an item row of `vault_id` (`list#VaultItems`), as `item_open` takes them, with the
/// revision the server names for it, which the next write follows.
pub fn item_args(vault_id: &str, row: &Value) -> Value {
    let text = |name: &str| row[name].as_str().unwrap_or("").to_string();
    let label = match text("itemName") {
        name if name.is_empty() => Value::Null,
        name => json!({ "item_type": text("vaultItemTypeId"), "binding": text("bindingKey"), "name": name }),
    };
    json!({ "vault_id": vault_id, "item_id": text("vaultItemId"), "key_version": row["keyVersion"], "label": label,
            "row_revision": row["revision"], "wrapped_item_key": row["wrappedItemKey"], "sealed_body": row["bodyCipher"] })
}

/// A website of an item for a site's `origin`: by its site (the default), or for an `http` origin by its origin, the
/// only mode that fills there.
fn site_entry(origin: &str) -> Value {
    if origin.starts_with("http://") {
        json!({ "uri": origin, "match": "origin" })
    } else {
        json!(origin)
    }
}

/// The user a site makes a passkey for: its handle (base64url), name and display name, as the site's request gives them.
pub struct PasskeyUser {
    pub handle: String,
    pub name: String,
    pub display_name: String,
}

/// A sign-in to save from a form.
pub struct NewLogin {
    pub name: String,
    pub username: String,
    pub password: Zeroizing<String>,
    /// The site it is for; empty for none, which the user adds to the item themselves.
    pub origin: String,
}

/// The characters of a generated password, by class: each class is used at least once.
const PASSWORD_CLASSES: [&str; 4] = [
    "abcdefghijkmnopqrstuvwxyz",
    "ABCDEFGHJKLMNPQRSTUVWXYZ",
    "23456789",
    "-_.!@#%^*+=",
];

/// A password of `length` characters (16 at least) from the OS's random source, with each of [`PASSWORD_CLASSES`]
/// (letters without the look-alike `l`, `I`, `O`, digits without `0` and `1`, symbols most sites take), every
/// character drawn without bias (§3.6, the generator on a `new-password` field).
pub fn generate_password(length: usize) -> Zeroizing<String> {
    let length = length.max(16);
    let all: Vec<char> = PASSWORD_CLASSES.concat().chars().collect();
    let pick = |from: &[char]| -> char {
        // rejection sampling: no byte past the last whole multiple of the set's size
        let limit = 256 - 256 % from.len();
        loop {
            let mut byte = [0_u8; 1];
            moqui_vault::rng::Rng::fill(&mut OsRng, &mut byte);
            if usize::from(byte[0]) < limit {
                return from[usize::from(byte[0]) % from.len()];
            }
        }
    };
    loop {
        let password: String = (0..length).map(|_| pick(&all)).collect();
        let every = PASSWORD_CLASSES
            .iter()
            .all(|class| password.chars().any(|c| class.contains(c)));
        if every {
            return Zeroizing::new(password);
        }
    }
}

/// Whether the frame at `frame_url` is the same site as its top document at `top_url` (§3.4: a frame of another site
/// gets no sign-in).
pub fn same_site(top_url: &str, frame_url: &str) -> bool {
    match (fill::site::parse(top_url), fill::site::parse(frame_url)) {
        (Some((top, _)), Some((frame, _))) => fill::same_site(&top, &frame),
        _ => false,
    }
}

impl Vaults {
    /// The host's session of `account`: whether it is open, the personal key, each personal vault and whether it is
    /// open (or what opens it), and how many items it holds.
    pub fn host_status(&self, account: &str) -> Value {
        self.sweep_at(now_ms());
        let open = moqui_lib::sync::lock(&self.open);
        let Some(entry) = open.get(&slot(account, HOST_PAGE)) else {
            return json!({ "open": false, "personal": false, "vaults": [], "items": 0 });
        };
        let personal = entry.session.personal_key_id().is_some();
        let (vaults, items) = entry.host.as_ref().map_or((Vec::new(), 0), |held| {
            let vaults = held
                .vaults
                .iter()
                .map(|vault| {
                    let opens_with = match (vault.lock.as_str(), vault.secret_kind.as_str()) {
                        (SINGLE_SECRET, "VsGenerated") => "generated",
                        (SINGLE_SECRET, _) => "password",
                        _ => "personal",
                    };
                    let left_out = (vault.older > 0).then(|| {
                        format!(
                            "{} of its items are left out: the server gave an older copy than this app has seen {}",
                            vault.older,
                            super::SEEN_AGAIN
                        )
                    });
                    json!({ "vaultId": vault.id, "name": vault.name, "open": vault.open, "opensWith": opens_with,
                            "error": vault.error, "leftOut": left_out })
                })
                .collect();
            (vaults, held.items.len())
        });
        let any_open = personal || items > 0;
        json!({ "open": any_open, "personal": personal, "vaults": vaults, "items": items })
    }

    /// Open the personal key of `account` in the host's session with its passphrase, then the vaults it opens.
    ///
    /// # Errors
    ///
    /// The server's or the module's refusal (a wrong passphrase among them).
    pub fn host_open_personal(&self, account: &str, rest: &dyn VaultRest, passphrase: &str) -> Result<Value, String> {
        let wrapped = rest
            .send("GET", "/personalKey/wrapped", None)
            .map_err(|err| err.to_string())?;
        let opened = self.call(
            account,
            HOST_PAGE,
            "personal_open",
            json!({ "personal_key_id": wrapped["personalKeyId"], "user_id": wrapped["userId"],
                    "public": wrapped["public"], "passphrase_wrap": wrapped["passphraseWrap"], "passphrase": passphrase }),
        )?;
        if opened["rewrapped"].is_object() {
            // a passphrase wrap made with older settings, made again: kept on the server as the page would
            if let Err(err) = rest.send(
                "POST",
                "/personalKey/rewrap",
                Some(&json!({ "personalKeyId": wrapped["personalKeyId"], "passphraseWrap": opened["rewrapped"] })),
            ) {
                tracing::info!("The vault key's new wrap was not kept: {err}");
            }
        }
        self.host_load(account, rest)
    }

    /// Open a single-secret vault of `account` in the host's session with its password (or its generated key), and
    /// read its items.
    ///
    /// # Errors
    ///
    /// The server's or the module's refusal.
    pub fn host_open_vault(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        secret: &str,
    ) -> Result<Value, String> {
        let vault = rest
            .send("GET", &format!("/vaults/{}", segment(vault_id)), None)
            .map_err(|err| err.to_string())?;
        let key_version = vault["vault"]["keyVersion"].as_u64().unwrap_or(0);
        let (op, secret_arg) = if vault["vault"]["secretKindEnumId"].as_str() == Some("VsGenerated") {
            ("vault_key_generated_open", "generated")
        } else {
            ("vault_key_password_open", "password")
        };
        let mut args = json!({ "vault_id": vault_id, "key_version": key_version, "wrap": vault["secretWrap"] });
        args[secret_arg] = Value::String(secret.trim().to_string());
        self.call(account, HOST_PAGE, op, args)?;
        self.load(account, rest, Some(vault_id), false)
    }

    /// Read `account`'s personal vaults, open those its open personal key opens, and keep the summaries of the open
    /// vaults' items. One vault or item that fails is noted and the rest read.
    ///
    /// # Errors
    ///
    /// The server's refusal of the list, or the session locked meanwhile.
    pub fn host_load(&self, account: &str, rest: &dyn VaultRest) -> Result<Value, String> {
        self.load(account, rest, None, false)
    }

    /// Read the open vaults of `account` again when what the host's session holds of them is older than `max_age_ms`:
    /// an item or a passkey another device or page made since is then offered. No prompt: the list is ciphertext and
    /// the session's keys are open. It is not the person's use: the idle clock stays where it was. Whether it was read
    /// again; `Ok(false)` when it is fresh or the session is locked.
    ///
    /// # Errors
    ///
    /// The server's refusal of the list (what was held stays); the session locked meanwhile (it stays locked); the
    /// device key no longer taken ([`ServerError::Revoked`]'s text: every session of the account locked and its device
    /// memory forgotten, as at a sign-out).
    pub fn host_refresh(&self, account: &str, rest: &dyn VaultRest, max_age_ms: i64) -> Result<bool, String> {
        let loaded = moqui_lib::sync::lock(&self.open)
            .get(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_ref())
            .map(|held| held.loaded);
        match loaded {
            Some(loaded) if now_ms() - loaded >= max_age_ms => self.load(account, rest, None, true).map(|_| true),
            _ => Ok(false),
        }
    }

    /// A module call of the host's session while it reads its vaults: refused when the session locked meanwhile
    /// (never one made anew), and the idle clock left alone when `passive` (a refresh).
    fn held_call(&self, account: &str, op: &str, args: Value, passive: bool) -> Result<Value, String> {
        self.call_as(
            account,
            HOST_PAGE,
            op,
            args,
            now_ms(),
            CallMode {
                existing: true,
                passive,
            },
        )
    }

    /// [`Self::host_load`], with `opened` the single-secret vault whose key was just opened, `passive` for a refresh
    /// (not the person's use). Refused when any session of the account locked while it read: what it read is not kept.
    fn load(&self, account: &str, rest: &dyn VaultRest, opened: Option<&str>, passive: bool) -> Result<Value, String> {
        // the lock count is the account's, so a page's own lock refuses a host's load too, as it does a restore: the
        // host reads again at its next query
        let locks = self.lock_count(account);
        let generation = self.load_generation.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
        let list = match rest.send("GET", "/vaults", None) {
            Ok(list) => list,
            Err(ServerError::Revoked) => {
                // the device key is no longer taken: nothing held is offered again
                self.signed_out(account);
                return Err(ServerError::Revoked.to_string());
            }
            Err(err) => return Err(err.to_string()),
        };
        let personal = self.is_open(account, HOST_PAGE);
        // the vaults open before, with whether others hold them and their key's version
        let was_open: Vec<(String, bool, i64)> = moqui_lib::sync::lock(&self.open)
            .get(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_ref())
            .map(|held| {
                held.vaults
                    .iter()
                    .filter(|vault| vault.open)
                    .map(|vault| (vault.id.clone(), vault.shared, vault.key_version))
                    .collect()
            })
            .unwrap_or_default();
        let mut checks: Option<Value> = None;
        let mut vaults = Vec::new();
        let mut items = Vec::new();
        for row in list["vaultList"].as_array().map(Vec::as_slice).unwrap_or_default() {
            // an operational vault only where the user may reveal its items: no other member reads a value of it
            let operational = row["vaultKindEnumId"].as_str() == Some(OPERATIONAL);
            if !(row["vaultKindEnumId"].as_str() == Some("VkPersonal")
                || operational && row["roleEnumId"].as_str() == Some(REVEAL_ROLE))
            {
                continue;
            }
            let text = |name: &str| row[name].as_str().unwrap_or("").to_string();
            let key_version = row["keyVersion"].as_i64().unwrap_or(1);
            let before = was_open.iter().find(|(id, _, _)| *id == text("vaultId"));
            // its key changed on another device since it opened here: a shared-key vault opens again below with the
            // personal key; a single-secret one asks for its secret again, and says why
            let rotated = before.is_some_and(|(_, _, version)| *version != key_version);
            let mut vault = HeldVault {
                id: text("vaultId"),
                name: text("vaultName"),
                lock: text("lockEnumId"),
                secret_kind: text("secretKindEnumId"),
                open: (before.is_some() && !rotated) || opened == Some(text("vaultId").as_str()),
                key_version,
                shared: before.is_some_and(|(_, shared, _)| *shared),
                error: None,
                older: 0,
            };
            if rotated && !vault.open && vault.lock != SHARED_KEY {
                vault.error = Some("Its key was changed on another device: open it again".to_string());
                // its old version's key goes, as an unlisted vault's does
                if let Some((id, _, version)) = before {
                    let args = json!({ "vault_id": id, "key_version": version });
                    if let Err(err) = self.held_call(account, "vault_key_forget", args, true) {
                        tracing::info!("The old key of the vault {id} was not dropped: {err}");
                    }
                }
            }
            if !vault.open && vault.lock == SHARED_KEY && personal {
                let checks = match &checks {
                    Some(checks) => checks.clone(),
                    None => {
                        let read = rest
                            .send("GET", "/keyChecks", None)
                            .map(|answer| answer["keyCheckList"].clone())
                            .unwrap_or(Value::Array(Vec::new()));
                        checks = Some(read.clone());
                        read
                    }
                };
                match self.open_shared(account, rest, &vault.id, &checks, passive) {
                    Ok(shared) => {
                        vault.open = true;
                        vault.shared = shared || operational;
                    }
                    Err(err) => {
                        tracing::info!("The vault {} did not open for the app's tools: {err}", vault.id);
                        vault.error = Some(err);
                    }
                }
            }
            // a personal vault's name is sealed in its header, never in vaultName (VaultServices create#Vault): opened
            // with the vault's key, as the page's loadItems does, so a new sign-in's vault is named where it is saved
            if vault.open && vault.name.is_empty() {
                if let Some(cipher) = row["headerCipher"].as_str().filter(|cipher| !cipher.is_empty()) {
                    let args =
                        json!({ "vault_id": vault.id, "key_version": vault.key_version, "header_cipher": cipher });
                    match self.held_call(account, "header_open", args, passive) {
                        Ok(opened) => vault.name = header_name(opened["header"].as_str().unwrap_or("")),
                        Err(err) => tracing::info!("The header of the vault {} does not open: {err}", vault.id),
                    }
                }
            }
            if vault.open {
                let path = format!("/vaults/{}/items", segment(&vault.id));
                let listed = rest.send("GET", &path, None).and_then(|mut answer| {
                    moqui_vault::listed::whole_items(&mut answer, |ids| {
                        rest.send("GET", &format!("{path}?itemIds={}", segment(ids)), None)
                    })
                });
                match listed {
                    Ok(rows) => {
                        let older = self.older_rows(account, &vault.id, &rows);
                        for row in &rows {
                            if row["vaultItemId"].as_str().is_some_and(|id| older.contains(id)) {
                                vault.older += 1;
                                continue;
                            }
                            let args = item_args(&vault.id, row);
                            if operational {
                                // its clear columns only: a deposited item the user's client has not taken in
                                // (`VwDeposit`) is not opened here either
                                if row["itemKeyWrapEnumId"].as_str() != Some("VwDeposit") {
                                    items.push(HeldItem {
                                        vault_id: vault.id.clone(),
                                        summary: label_summary(&args),
                                        args,
                                        operational: true,
                                        revealed_until: None,
                                    });
                                }
                                continue;
                            }
                            match self.held_call(account, "item_summary", args.clone(), passive) {
                                Ok(summary) => items.push(HeldItem {
                                    vault_id: vault.id.clone(),
                                    args,
                                    summary,
                                    operational: false,
                                    revealed_until: None,
                                }),
                                Err(err) => {
                                    vault.older += usize::from(err.contains(moqui_vault::ops::OLDER_ITEM));
                                    tracing::info!(
                                        "An item of the vault {} does not open for the app's tools: {err}",
                                        vault.id
                                    );
                                }
                            }
                        }
                    }
                    Err(err) => vault.error = Some(err.to_string()),
                }
            }
            vaults.push(vault);
        }
        // a vault open here that the list no longer names (the user no longer holds it): its key dropped
        for (id, _, version) in &was_open {
            if !vaults.iter().any(|vault| vault.id == *id) {
                let args = json!({ "vault_id": id, "key_version": version });
                if let Err(err) = self.held_call(account, "vault_key_forget", args, true) {
                    tracing::info!("The key of the vault {id}, no longer listed, was not dropped: {err}");
                }
            }
        }
        {
            let mut open = moqui_lib::sync::lock(&self.open);
            // a lock while it read (of any of the account's sessions) is kept: what was read goes, as at a restore
            if self.lock_count(account) != locks {
                return Err("The vault locked while it was read".to_string());
            }
            let entry = open
                .get_mut(&slot(account, HOST_PAGE))
                .ok_or("The vault locked while it was read")?;
            // a later load stored first (a save or a new passkey's while a refresh waited on a slow server): its list
            // stays, newer than this one's
            if entry.host.as_ref().is_none_or(|held| held.generation < generation) {
                entry.host = Some(Held {
                    vaults,
                    items,
                    loaded: now_ms(),
                    generation,
                });
            }
        }
        Ok(self.host_status(account))
    }

    /// The ids of the rows the server names at a lower revision than the body this app opened (`revisions_seen`).
    fn older_rows(&self, account: &str, vault_id: &str, rows: &[Value]) -> std::collections::BTreeSet<String> {
        let items: Vec<Value> = rows
            .iter()
            .map(|row| json!({ "item_id": row["vaultItemId"], "revision": row["revision"] }))
            .collect();
        match self.revisions_seen(account, &json!({ "vault_id": vault_id, "items": items })) {
            Ok(seen) => seen["older"]
                .as_array()
                .map(|ids| ids.iter().filter_map(|id| id.as_str().map(str::to_string)).collect())
                .unwrap_or_default(),
            Err(err) => {
                // each body is still held to what was seen when it is opened
                tracing::error!("The item revisions seen of the vault {vault_id} were not compared: {err}");
                std::collections::BTreeSet::new()
            }
        }
    }

    /// Open a shared-key vault's key of its current version through its chain, as a page does. Answers whether
    /// someone besides the user (not a recovery key) holds it.
    fn open_shared(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        checks: &Value,
        passive: bool,
    ) -> Result<bool, String> {
        let vault = rest
            .send("GET", &format!("/vaults/{}", segment(vault_id)), None)
            .map_err(|err| err.to_string())?;
        let key_version = vault["vault"]["keyVersion"].as_u64().unwrap_or(0);
        let wrap = vault["wraps"]
            .as_array()
            .and_then(|wraps| {
                wraps
                    .iter()
                    .find(|wrap| wrap["key_version"].as_u64() == Some(key_version))
            })
            .cloned()
            .ok_or("this user holds no wrap of the vault's current key")?;
        // `remembered` is the app's own, put in by `call`
        self.held_call(
            account,
            "vault_key_open",
            json!({ "entries": vault["entries"], "key_checks": checks, "wrap": wrap }),
            passive,
        )?;
        let holders: std::collections::BTreeSet<&str> = vault["memberList"]
            .as_array()
            .map(Vec::as_slice)
            .unwrap_or_default()
            .iter()
            .filter_map(|member| member["userId"].as_str())
            .filter(|user| moqui_vault::keyversion::recovery_key_of(user).is_none())
            .collect();
        Ok(holders.len() > 1)
    }

    /// Record a fill or a copy (`VeItemFill`, `VeItemCopy`) of an item whose vault others hold, naming the item's own
    /// `uri` that matched (`record#VaultItemUse`); nothing is sent for a vault the user holds alone (D8). Answers
    /// whether it was sent.
    pub fn host_record_use(
        &self,
        rest: &dyn VaultRest,
        item: &HostItem,
        use_kind: &str,
        uri: Option<&str>,
    ) -> Result<bool, String> {
        if !item.shared {
            return Ok(false);
        }
        let body = json!({ "useEnumId": use_kind, "uri": uri.unwrap_or("") });
        rest.send("POST", &format!("/items/{}/use", segment(&item.item_id)), Some(&body))
            .map_err(|err| err.to_string())?;
        Ok(true)
    }

    /// The items of `account`'s host session, as they are listed.
    pub fn host_items(&self, account: &str) -> Vec<HostItem> {
        let now = now_ms();
        moqui_lib::sync::lock(&self.open)
            .get_mut(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_mut())
            .map(|held| {
                held.items.iter_mut().for_each(|item| item.expire(now));
                held.items.iter().map(|item| item.view(&held.vaults)).collect()
            })
            .unwrap_or_default()
    }

    /// The sign-in items that may be filled into the frame at `frame_url` of the document at `top_url`, best first
    /// (`moqui_vault::fill::sign_in`): the logins, with what matched.
    pub fn host_matches(&self, account: &str, top_url: &str, frame_url: &str) -> Vec<(HostItem, Candidate)> {
        let items: Vec<HostItem> = self
            .host_items(account)
            .into_iter()
            .filter(|item| item.item_type == "login")
            .collect();
        let uris: Vec<Vec<ItemUri>> = items.iter().map(|item| item.uris.clone()).collect();
        fill::sign_in(top_url, frame_url, &uris)
            .into_iter()
            .map(|candidate| (items[candidate.item].clone(), candidate))
            .collect()
    }

    /// The sign-ins for an Android app's autofill request (plans/archive/Autofill-Tools.md §3.12): a known browser's site
    /// (`web_domain`, taken from no other app), else the app itself by its package and signing certificates
    /// (`moqui_vault::fill::app`).
    pub fn host_app_matches(
        &self,
        account: &str,
        package: &str,
        certificates: &[String],
        web_domain: Option<&str>,
        web_scheme: Option<&str>,
    ) -> Vec<(HostItem, Candidate)> {
        let items: Vec<HostItem> = self
            .host_items(account)
            .into_iter()
            .filter(|item| item.item_type == "login")
            .collect();
        let uris: Vec<Vec<ItemUri>> = items.iter().map(|item| item.uris.clone()).collect();
        fill::app::for_request(package, certificates, web_domain, web_scheme, &uris)
            .into_iter()
            .map(|candidate| (items[candidate.item].clone(), candidate))
            .collect()
    }

    /// The passkeys of `account`'s host session for the relying party `rp_id` (plans/archive/Autofill-Tools.md §3.13), those
    /// of `allowed` credential ids when it names any.
    pub fn host_passkeys(&self, account: &str, rp_id: &str, allowed: &[String]) -> Vec<HostItem> {
        self.host_items(account)
            .into_iter()
            .filter(|item| item.item_type == moqui_vault::passkey::PASSKEY_TYPE && !item.operational)
            .filter(|item| item.shown["rpId"].as_str() == Some(rp_id))
            .filter(|item| {
                allowed.is_empty()
                    || item.shown["credentialId"]
                        .as_str()
                        .is_some_and(|id| allowed.iter().any(|one| one == id))
            })
            .collect()
    }

    /// A new passkey for `rp_id` and a user in `vault_id` (an open vault of the session), made in the module and kept
    /// as a new item on the server; the session's items are read again. Answers what the page gets: the credential
    /// id, the attestation object, the authenticator data and the public key (base64url), with the item's id. The
    /// authenticator data says the user was verified only when `user_verified` (the caller verified the person at
    /// this use). `app_uri`, an Android app's `androidapp://` URI the passkey is made for, is kept among its
    /// websites.
    ///
    /// # Errors
    ///
    /// The vault not open here, the module's refusal, or the server's.
    #[allow(clippy::too_many_arguments)]
    pub fn host_passkey_create(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        rp_id: &str,
        user: &PasskeyUser,
        user_verified: bool,
        app_uri: Option<&str>,
    ) -> Result<Value, String> {
        let key_version = moqui_lib::sync::lock(&self.open)
            .get(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_ref())
            .and_then(|held| held.vaults.iter().find(|vault| vault.id == vault_id && vault.open))
            .map(|vault| vault.key_version)
            .ok_or("That vault is not open here")?;
        let mut bytes = [0_u8; 12];
        moqui_vault::rng::Rng::fill(&mut OsRng, &mut bytes);
        let item_id = format!("i-{}", moqui_vault::text::hex(&bytes));
        let mut made = self.call(
            account,
            HOST_PAGE,
            "passkey_create",
            json!({ "vault_id": vault_id, "item_id": item_id, "key_version": key_version, "rp_id": rp_id,
                    "user_handle": user.handle, "user_name": user.name, "user_display_name": user.display_name,
                    "user_verified": user_verified, "app_uri": app_uri }),
        )?;
        let create = json!({ "vaultItemId": item_id, "keyVersion": key_version,
                             "wrappedItemKey": made["wrapped_item_key"], "bodyCipher": made["sealed_body"] });
        rest.send("POST", &format!("/vaults/{}/items", segment(vault_id)), Some(&create))
            .map_err(|err| err.to_string())?;
        self.load(account, rest, None, false)?;
        if let Some(fields) = made.as_object_mut() {
            fields.remove("wrapped_item_key");
            fields.remove("sealed_body");
        }
        made["itemId"] = json!(item_id);
        made["vaultId"] = json!(vault_id);
        Ok(made)
    }

    /// An assertion by the passkey `item_id` for `rp_id` (the item's own, checked in the module) over
    /// `client_data_hash` (hex); its use recorded for a vault others hold. Answers the authenticator data (the user
    /// verified only when `user_verified`), the signature, the credential id and the user handle (base64url).
    ///
    /// # Errors
    ///
    /// The session locked, no such item, or the module's refusal (another relying party, not a passkey).
    #[allow(clippy::too_many_arguments)]
    pub fn host_passkey_assert(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        item_id: &str,
        rp_id: &str,
        client_data_hash: &str,
        user_verified: bool,
    ) -> Result<Value, String> {
        let item = self
            .host_item(account, vault_id, item_id)
            .ok_or("The vault is locked, or has no such item")?;
        let mut args = self.held_args(account, vault_id, item_id)?;
        args["rp_id"] = json!(rp_id);
        args["client_data_hash"] = json!(client_data_hash);
        args["user_verified"] = json!(user_verified);
        let answer = self.call(account, HOST_PAGE, "passkey_assert", args)?;
        if let Err(err) = self.host_record_use(rest, &item, "VeItemFill", Some(&format!("https://{rp_id}"))) {
            tracing::warn!("The passkey's use was not recorded in the vault's events: {err}");
        }
        Ok(answer)
    }

    /// The items whose name, websites or unmasked fields hold `text` (any case), in their order.
    pub fn host_search(&self, account: &str, text: &str) -> Vec<HostItem> {
        let text = text.trim().to_lowercase();
        self.host_items(account)
            .into_iter()
            .filter(|item| {
                text.is_empty()
                    || item.name.to_lowercase().contains(&text)
                    || item.uris.iter().any(|uri| uri.uri.to_lowercase().contains(&text))
                    || item.shown.as_object().is_some_and(|fields| {
                        fields
                            .values()
                            .any(|value| value.as_str().is_some_and(|v| v.to_lowercase().contains(&text)))
                    })
            })
            .collect()
    }

    fn held_args(&self, account: &str, vault_id: &str, item_id: &str) -> Result<Value, String> {
        let now = now_ms();
        let mut open = moqui_lib::sync::lock(&self.open);
        let item = open
            .get_mut(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_mut())
            .and_then(|held| {
                held.items
                    .iter_mut()
                    .find(|item| item.vault_id == vault_id && item.args["item_id"].as_str() == Some(item_id))
            })
            .ok_or_else(|| "The vault is locked, or has no such item".to_string())?;
        item.expire(now);
        if item.operational && item.revealed_until.is_none() {
            return Err("An operational item's value is read by a reveal first".to_string());
        }
        Ok(item.args.clone())
    }

    /// The reveals past at `now` dropped, as a use after that time drops them.
    #[cfg(test)]
    pub(crate) fn expire_reveals_at(&self, account: &str, now: i64) {
        if let Some(held) = moqui_lib::sync::lock(&self.open)
            .get_mut(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_mut())
        {
            held.items.iter_mut().for_each(|item| item.expire(now));
        }
    }

    /// Reveal an operational item of `account`'s host session for the user's pick (`reveal#VaultItem`, which records a
    /// `VeReveal` before it answers): its body read and summarized here and kept for [`REVEAL_FOR_MS`], so the fill
    /// that follows checks its websites against the frame (§3.4) and opens the value it fills. A personal item is
    /// answered as it is held.
    ///
    /// # Errors
    ///
    /// The session locked, no such item, the server's refusal (no reveal role), or the module's.
    pub fn host_reveal(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        item_id: &str,
    ) -> Result<HostItem, String> {
        let item = self
            .host_item(account, vault_id, item_id)
            .ok_or("The vault is locked, or has no such item")?;
        if !item.operational || item.revealed {
            return Ok(item);
        }
        let answer = rest
            .send("POST", &format!("/items/{}/reveal", segment(item_id)), Some(&json!({})))
            .map_err(|err| err.to_string())?;
        if answer["vaultId"].as_str().is_some_and(|id| id != vault_id) {
            return Err("The server revealed an item of another vault".to_string());
        }
        let args = item_args(vault_id, &answer);
        let summary = self.call(account, HOST_PAGE, "item_summary", args.clone())?;
        let mut open = moqui_lib::sync::lock(&self.open);
        let held = open
            .get_mut(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_mut())
            .ok_or("The vault locked while the item was revealed")?;
        let kept = held
            .items
            .iter_mut()
            .find(|kept| kept.vault_id == vault_id && kept.args["item_id"].as_str() == Some(item_id))
            .ok_or("The vault has no such item")?;
        kept.args = args;
        kept.summary = summary;
        kept.revealed_until = Some(now_ms() + REVEAL_FOR_MS);
        Ok(kept.view(&held.vaults))
    }

    /// The item `item_id` of `vault_id` in `account`'s host session, as the tools show it.
    pub fn host_item(&self, account: &str, vault_id: &str, item_id: &str) -> Option<HostItem> {
        self.host_items(account)
            .into_iter()
            .find(|item| item.vault_id == vault_id && item.item_id == item_id)
    }

    /// Add `origin` (a site's `scheme://host[:port]`) to a sign-in's websites, as the user asked in the picker (§3.4:
    /// a durable, visible change, never a one-time fill): its body opened, the website added (an `http` origin with
    /// the `origin` mode, the only one that fills there; else as the default, its site), sealed again and sent as the
    /// item's next revision; the session's items are read again.
    ///
    /// # Errors
    ///
    /// The session locked, no such item, the module's refusal, or the server's (a revision made elsewhere meanwhile).
    pub fn host_add_uri(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        item_id: &str,
        origin: &str,
    ) -> Result<Value, String> {
        let entry = site_entry(origin);
        self.edit_body(account, rest, vault_id, item_id, move |body| {
            match body["uris"].as_array_mut() {
                Some(uris) => uris.push(entry),
                None => body["uris"] = json!([entry]),
            }
        })
    }

    /// A sign-in's password changed to `password`, as the user asked from a form (§3.6: "Update the password"): a new
    /// revision of the item.
    ///
    /// # Errors
    ///
    /// As [`Self::host_add_uri`].
    pub fn host_set_password(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        item_id: &str,
        password: &str,
    ) -> Result<Value, String> {
        let password = Zeroizing::new(password.to_string());
        self.edit_body(account, rest, vault_id, item_id, move |body| {
            body["fields"]["password"] = json!(password.as_str());
        })
    }

    /// A new sign-in in `vault_id` (an open vault of the session), as the user asked from a form (§3.6: "Save this
    /// sign-in"): named `name`, its username and password, the site's `origin` its website; sealed at the vault's key
    /// version and made on the server; the session's items are read again.
    ///
    /// # Errors
    ///
    /// The vault locked or not open here, the module's refusal, or the server's (no right to write in the vault).
    pub fn host_new_login(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        sign_in: &NewLogin,
    ) -> Result<Value, String> {
        let key_version = moqui_lib::sync::lock(&self.open)
            .get(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_ref())
            .and_then(|held| held.vaults.iter().find(|vault| vault.id == vault_id && vault.open))
            .map(|vault| vault.key_version)
            .ok_or("That vault is not open here")?;
        let mut bytes = [0_u8; 12];
        moqui_vault::rng::Rng::fill(&mut OsRng, &mut bytes);
        let item_id = format!("i-{}", moqui_vault::text::hex(&bytes));
        let mut value = json!({ "v": 1, "type": "login", "name": sign_in.name, "fields": {
                                    "username": sign_in.username, "password": sign_in.password.as_str() },
                                "uris": if sign_in.origin.is_empty() { json!([]) } else { json!([site_entry(&sign_in.origin)]) } });
        let body = Zeroizing::new(moqui_vault::ops::shapes::to_text(&value));
        // the body's value cleared once it is text, as the text is when it goes
        moqui_vault::ops::shapes::scrub(&mut value);
        let sealed = self.call(
            account,
            HOST_PAGE,
            "item_seal",
            json!({ "vault_id": vault_id, "item_id": item_id, "key_version": key_version, "revision": 1,
                    "body": body.as_str() }),
        )?;
        let create = json!({ "vaultItemId": item_id, "keyVersion": key_version,
                             "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"] });
        rest.send("POST", &format!("/vaults/{}/items", segment(vault_id)), Some(&create))
            .map_err(|err| err.to_string())?;
        let mut status = self.load(account, rest, None, false)?;
        status["itemId"] = json!(item_id);
        Ok(status)
    }

    /// An item's body opened, changed by `change`, sealed again and sent as its next revision; the items read again.
    fn edit_body(
        &self,
        account: &str,
        rest: &dyn VaultRest,
        vault_id: &str,
        item_id: &str,
        change: impl FnOnce(&mut Value),
    ) -> Result<Value, String> {
        if self
            .host_item(account, vault_id, item_id)
            .is_some_and(|item| item.operational)
        {
            return Err("An operational item is changed in its vault, not from here".to_string());
        }
        let args = self.held_args(account, vault_id, item_id)?;
        let row_revision = args["row_revision"].as_u64().unwrap_or(0);
        let mut opened = self.call(account, HOST_PAGE, "item_open", args.clone())?;
        let text = Zeroizing::new(opened["body"].as_str().unwrap_or("").to_string());
        let opened_revision = opened["revision"].take();
        moqui_vault::ops::shapes::scrub(&mut opened);
        let mut parsed: Value = serde_json::from_str(&text).map_err(|_| "the item does not read".to_string())?;
        change(&mut parsed);
        let body = Zeroizing::new(moqui_vault::ops::shapes::to_text(&parsed));
        // the parsed body's secrets (and a new password the change put there) cleared, as the text's are
        moqui_vault::ops::shapes::scrub(&mut parsed);
        let sealed = self.call(
            account,
            HOST_PAGE,
            "item_seal",
            json!({ "vault_id": vault_id, "item_id": item_id, "key_version": args["key_version"],
                    "revision": row_revision + 1, "opened_revision": opened_revision, "body": body.as_str(), "wrapped_item_key": args["wrapped_item_key"],
                    "wrapped_key_version": args["key_version"] }),
        )?;
        let update = json!({ "expectedRevision": row_revision, "keyVersion": args["key_version"],
                             "newItemKey": sealed["new_item_key"],
                             "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"] });
        rest.send("PUT", &format!("/items/{}", segment(item_id)), Some(&update))
            .map_err(|err| err.to_string())?;
        self.load(account, rest, None, false)
    }

    /// One field of an item, opened for this one use (a copy, a reveal, a fill); the rest of its body is dropped.
    ///
    /// # Errors
    ///
    /// The session locked, no such item or field, or the module's refusal.
    pub fn host_field(
        &self,
        account: &str,
        vault_id: &str,
        item_id: &str,
        field: &str,
    ) -> Result<Zeroizing<String>, String> {
        let args = self.held_args(account, vault_id, item_id)?;
        let mut opened = self.call(account, HOST_PAGE, "item_open", args)?;
        let body = Zeroizing::new(opened["body"].as_str().unwrap_or("").to_string());
        moqui_vault::ops::shapes::scrub(&mut opened);
        let mut parsed: Value = serde_json::from_str(&body).map_err(|_| "the item does not read".to_string())?;
        let value = parsed["fields"][field]
            .as_str()
            .map(|value| Zeroizing::new(value.to_string()));
        moqui_vault::ops::shapes::scrub(&mut parsed);
        value.ok_or_else(|| format!("the item has no {field}"))
    }

    /// The one-time codes of an item's seed now: `{code, next, remaining_ms, period, digits}`. Passive, as a page's
    /// list of codes is: it does not keep the session from its idle lock.
    ///
    /// # Errors
    ///
    /// The session locked, no such item, or no seed.
    pub fn host_code(&self, account: &str, vault_id: &str, item_id: &str) -> Result<Value, String> {
        let mut args = self.held_args(account, vault_id, item_id)?;
        args["now"] = json!(now_ms());
        self.call(account, HOST_PAGE, "item_otp", args)
    }
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
