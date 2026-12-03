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

//! The host's vault session (plans/Autofill-Tools.md §3.5): the one no page reaches, for the app's own tools (the
//! quick viewer, a web tab's fill). It is the session of the page [`HOST_PAGE`] in [`Vaults`], so it locks as a
//! page's does (its idle time, the OS's lock and sleep, sign-out, revocation, another account) and keeps the same
//! rollback memory, and device memory opens it as it opens a page's.
//!
//! A page hands its session the item ciphertexts; the host reads them itself, through [`VaultRest`]: HTTP with the
//! account's device key ([`HttpVaultRest`]), or in process for the desktop's node in process, which has no port. It
//! keeps each item's summary (type, name, websites, the unmasked fields; never a secret) while the session is open,
//! and opens one item when a value is asked for. Only the personal vaults: an operational item is read through the
//! server's reveal, which records it (AT4).

use moqui_vault::rng::OsRng;
use serde_json::{json, Value};
use zeroize::Zeroizing;

use moqui_vault::fill::{self, Candidate, ItemUri};

use super::server::{answer_of, client, send_keyed, MemoryServer, Registered, ServerError};
#[cfg(test)]
use super::DEFAULT_IDLE_MINUTES;
use super::{now_ms, slot, Vaults};

/// The page label of the host's session.
pub const HOST_PAGE: &str = "host";

/// The vault REST (`/rest/s1/vault`) of an account's server, as its device key may call it.
pub trait VaultRest: Send + Sync {
    /// `method` (`GET`, `POST`, `PUT`, `DELETE`) of `path` under `/rest/s1/vault` (`/vaults`), with a JSON body.
    ///
    /// # Errors
    ///
    /// [`ServerError::Revoked`] when the device key is no longer taken, else why the server did not answer.
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError>;

    /// The same with another resource of the server's REST: `path` under `/rest/s1/` (`moqui/wiki/capture`), for the
    /// app's other tools (a capture, plans/Autofill-Tools.md §3.10). None by default.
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
}

struct HeldItem {
    vault_id: String,
    /// The module's arguments that name the item: its ids, key version, revision, wrapped key and sealed body.
    args: Value,
    /// The module's summary: type, name, uris, tags, the unmasked fields, and the seed's description.
    summary: Value,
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
}

impl HostItem {
    pub fn to_json(&self) -> Value {
        let uris: Vec<Value> = self
            .uris
            .iter()
            .map(|uri| json!({ "uri": uri.uri, "match": uri.mode.as_str() }))
            .collect();
        json!({ "vaultId": self.vault_id, "itemId": self.item_id, "type": self.item_type, "name": self.name,
                "uris": uris, "shown": self.shown, "hasCode": self.has_code, "shared": self.shared })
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
            shared: vaults.iter().any(|vault| vault.id == self.vault_id && vault.shared),
        }
    }
}

const SHARED_KEY: &str = "VlSharedKey";
const SINGLE_SECRET: &str = "VlSingleSecret";

/// The module's arguments that name an item row of `vault_id` (`list#VaultItems`), as `item_open` takes them, with its
/// revision, which the rollback memory checks.
pub fn item_args(vault_id: &str, row: &Value) -> Value {
    let text = |name: &str| row[name].as_str().unwrap_or("").to_string();
    let label = match text("itemName") {
        name if name.is_empty() => Value::Null,
        name => json!({ "item_type": text("vaultItemTypeId"), "binding": text("bindingKey"), "name": name }),
    };
    json!({ "vault_id": vault_id, "item_id": text("vaultItemId"), "key_version": row["keyVersion"], "label": label,
            "revision": row["revision"], "wrapped_item_key": row["wrappedItemKey"], "sealed_body": row["bodyCipher"] })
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

/// A sign-in to save from a form.
pub struct NewLogin {
    pub name: String,
    pub username: String,
    pub password: Zeroizing<String>,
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
                    json!({ "vaultId": vault.id, "name": vault.name, "open": vault.open, "opensWith": opens_with,
                            "error": vault.error })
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
        self.load(account, rest, Some(vault_id))
    }

    /// Read `account`'s personal vaults, open those its open personal key opens, and keep the summaries of the open
    /// vaults' items. One vault or item that fails is noted and the rest read.
    ///
    /// # Errors
    ///
    /// The server's refusal of the list, or the session locked meanwhile.
    pub fn host_load(&self, account: &str, rest: &dyn VaultRest) -> Result<Value, String> {
        self.load(account, rest, None)
    }

    /// [`Self::host_load`], with `opened` the single-secret vault whose key was just opened.
    fn load(&self, account: &str, rest: &dyn VaultRest, opened: Option<&str>) -> Result<Value, String> {
        let list = rest.send("GET", "/vaults", None).map_err(|err| err.to_string())?;
        let personal = self.is_open(account, HOST_PAGE);
        // the vaults open before, with whether others hold them
        let was_open: Vec<(String, bool)> = moqui_lib::sync::lock(&self.open)
            .get(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_ref())
            .map(|held| {
                held.vaults
                    .iter()
                    .filter(|vault| vault.open)
                    .map(|vault| (vault.id.clone(), vault.shared))
                    .collect()
            })
            .unwrap_or_default();
        let mut checks: Option<Value> = None;
        let mut vaults = Vec::new();
        let mut items = Vec::new();
        for row in list["vaultList"].as_array().map(Vec::as_slice).unwrap_or_default() {
            if row["vaultKindEnumId"].as_str() != Some("VkPersonal") {
                continue;
            }
            let text = |name: &str| row[name].as_str().unwrap_or("").to_string();
            let before = was_open.iter().find(|(id, _)| *id == text("vaultId"));
            let mut vault = HeldVault {
                id: text("vaultId"),
                name: text("vaultName"),
                lock: text("lockEnumId"),
                secret_kind: text("secretKindEnumId"),
                open: before.is_some() || opened == Some(text("vaultId").as_str()),
                key_version: row["keyVersion"].as_i64().unwrap_or(1),
                shared: before.is_some_and(|(_, shared)| *shared),
                error: None,
            };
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
                match self.open_shared(account, rest, &vault.id, &checks) {
                    Ok(shared) => {
                        vault.open = true;
                        vault.shared = shared;
                    }
                    Err(err) => {
                        tracing::info!("The vault {} did not open for the app's tools: {err}", vault.id);
                        vault.error = Some(err);
                    }
                }
            }
            if vault.open {
                match rest.send("GET", &format!("/vaults/{}/items", segment(&vault.id)), None) {
                    Ok(answer) => {
                        for row in answer["itemList"].as_array().map(Vec::as_slice).unwrap_or_default() {
                            let args = item_args(&vault.id, row);
                            match self.call(account, HOST_PAGE, "item_summary", args.clone()) {
                                Ok(summary) => items.push(HeldItem {
                                    vault_id: vault.id.clone(),
                                    args,
                                    summary,
                                }),
                                Err(err) => tracing::info!(
                                    "An item of the vault {} does not open for the app's tools: {err}",
                                    vault.id
                                ),
                            }
                        }
                    }
                    Err(err) => vault.error = Some(err.to_string()),
                }
            }
            vaults.push(vault);
        }
        {
            let mut open = moqui_lib::sync::lock(&self.open);
            let entry = open
                .get_mut(&slot(account, HOST_PAGE))
                .ok_or("The vault locked while it was read")?;
            entry.host = Some(Held { vaults, items });
        }
        Ok(self.host_status(account))
    }

    /// Open a shared-key vault's key of its current version through its chain, as a page does. Answers whether
    /// someone besides the user (not a recovery key) holds it.
    fn open_shared(&self, account: &str, rest: &dyn VaultRest, vault_id: &str, checks: &Value) -> Result<bool, String> {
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
        self.call(
            account,
            HOST_PAGE,
            "vault_key_open",
            json!({ "entries": vault["entries"], "key_checks": checks, "wrap": wrap }),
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
        moqui_lib::sync::lock(&self.open)
            .get(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_ref())
            .map(|held| held.items.iter().map(|item| item.view(&held.vaults)).collect())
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
        moqui_lib::sync::lock(&self.open)
            .get(&slot(account, HOST_PAGE))
            .and_then(|entry| entry.host.as_ref())
            .and_then(|held| {
                held.items
                    .iter()
                    .find(|item| item.vault_id == vault_id && item.args["item_id"].as_str() == Some(item_id))
            })
            .map(|item| item.args.clone())
            .ok_or_else(|| "The vault is locked, or has no such item".to_string())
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
        let body = Zeroizing::new(
            json!({ "v": 1, "type": "login", "name": sign_in.name, "fields": {
                        "username": sign_in.username, "password": sign_in.password.as_str() },
                    "uris": [site_entry(&sign_in.origin)] })
            .to_string(),
        );
        let sealed = self.call(
            account,
            HOST_PAGE,
            "item_seal",
            json!({ "vault_id": vault_id, "item_id": item_id, "key_version": key_version, "body": body.as_str() }),
        )?;
        let create = json!({ "vaultItemId": item_id, "keyVersion": key_version,
                             "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"] });
        rest.send("POST", &format!("/vaults/{}/items", segment(vault_id)), Some(&create))
            .map_err(|err| err.to_string())?;
        let mut status = self.load(account, rest, None)?;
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
        let args = self.held_args(account, vault_id, item_id)?;
        let mut opened = self.call(account, HOST_PAGE, "item_open", args.clone())?;
        let text = Zeroizing::new(opened["body"].as_str().unwrap_or("").to_string());
        moqui_vault::ops::shapes::scrub(&mut opened);
        let mut body: Value = serde_json::from_str(&text).map_err(|_| "the item does not read".to_string())?;
        change(&mut body);
        let body = Zeroizing::new(body.to_string());
        let sealed = self.call(
            account,
            HOST_PAGE,
            "item_seal",
            json!({ "vault_id": vault_id, "item_id": item_id, "key_version": args["key_version"],
                    "body": body.as_str() }),
        )?;
        let update = json!({ "expectedRevision": args["revision"], "keyVersion": args["key_version"],
                             "wrappedItemKey": sealed["wrapped_item_key"], "bodyCipher": sealed["sealed_body"] });
        rest.send("PUT", &format!("/items/{}", segment(item_id)), Some(&update))
            .map_err(|err| err.to_string())?;
        self.load(account, rest, None)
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
