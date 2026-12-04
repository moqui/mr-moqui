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

//! The host's vault session for the app's own tools (plans/archive/Autofill-Tools.md §3.5, D9), in every mode: in the client,
//! the current account's, through its server with its device key; in the node modes, the app is a client of its own
//! node, with a device key of its own made by signing in once (`/rest/login` with `createLoginKey`, as the client's
//! sign-in does, so the key is in the user's device list and revoked there), kept in the OS key store, and the vault
//! REST reached in process (the node in process has no port) or on the sidecar's loopback port. No page ever holds
//! that key: the sign-in is the quick viewer's, the app's own page.

use std::sync::Arc;

use moqui_client::keys::Keys;
use moqui_client::vault::host::{answer, HttpVaultRest, RestMemory, VaultRest};
use moqui_client::vault::server::{MemoryServer, ServerError};
use moqui_client::vault::Vaults;
use moqui_lib::remote_login::SignIn;
use serde_json::{json, Value};
use tauri::{AppHandle, Manager};
use zeroize::Zeroizing;

use crate::node::Mode;

/// The account name of the app's own node in its vault sessions and its key store.
pub(crate) const NODE_ACCOUNT: &str = "node";

/// The node modes' vault sessions and the app's device key for its own node (managed in the node modes only).
pub(crate) struct NodeVault {
    pub(crate) vaults: Vaults,
    pub(crate) keys: Keys,
}

impl NodeVault {
    /// In `dir`, the app's config directory: the sessions' files in `node-vault/`, the key in the OS key store (or the
    /// file the client falls back to), with device memory's keys beside it.
    pub(crate) fn open(dir: &std::path::Path) -> Self {
        let base = dir.join("node-vault");
        let vaults = Vaults::new(&base);
        vaults.set_memory_keys(Box::new(crate::client::keystore::open_memory_keys(&base.join("keys"))));
        Self {
            vaults,
            keys: crate::client::keystore::open_keys(&base.join("keys")),
        }
    }
}

enum Owner {
    Client(Arc<moqui_client::app::Client>),
    Node(Arc<NodeVault>),
}

/// Whose vault the tools use now, and how to reach its server.
pub(crate) struct Host {
    owner: Owner,
    pub(crate) account: String,
    /// None in a node mode before the app signed in to its node, or for a client account with no key.
    pub(crate) rest: Option<Box<dyn VaultRest>>,
    /// Whom the vault is of, as the viewer names it.
    pub(crate) who: String,
}

impl Host {
    pub(crate) fn vaults(&self) -> &Vaults {
        match &self.owner {
            Owner::Client(core) => core.vault(),
            Owner::Node(node) => &node.vaults,
        }
    }

    /// The server's REST, or why there is none yet.
    pub(crate) fn rest(&self) -> Result<&dyn VaultRest, String> {
        self.rest.as_deref().ok_or_else(|| "Sign in first".to_string())
    }

    /// Device memory's server record, over the same REST.
    pub(crate) fn memory(&self) -> Result<RestMemory<'_>, String> {
        self.rest().map(RestMemory)
    }

    pub(crate) fn is_node(&self) -> bool {
        matches!(self.owner, Owner::Node(_))
    }

    /// The server took the key no more: in a node mode the app forgets it (signing in again makes another), and the
    /// session locks.
    pub(crate) fn revoked(&self) {
        self.vaults().lock(&self.account);
        if let Owner::Node(node) = &self.owner {
            if let Err(err) = node.keys.delete(NODE_ACCOUNT) {
                tracing::warn!("The app's revoked key for its node was not forgotten: {err}");
            }
        }
    }
}

/// The tools' vault now: the current client account's, or the app's own node's.
pub(crate) fn host(app: &AppHandle) -> Result<Host, String> {
    if let Some(client) = app.try_state::<crate::client::Client>() {
        let core = Arc::clone(&client.core);
        let (account, key) = core.current().ok_or("Sign in to a server first")?;
        let rest = key.map(|key| {
            Box::new(HttpVaultRest {
                server: account.server.clone(),
                key: Zeroizing::new(key),
            }) as Box<dyn VaultRest>
        });
        let who = if account.display.is_empty() {
            account.username.clone()
        } else {
            account.display.clone()
        };
        return Ok(Host {
            owner: Owner::Client(core),
            account: account.id,
            rest,
            who,
        });
    }
    let node = app
        .try_state::<Arc<NodeVault>>()
        .ok_or("The app's node has not started")?;
    let node = Arc::clone(&node);
    let rest = node.keys.get(NODE_ACCOUNT).and_then(|key| node_rest(app, key));
    Ok(Host {
        owner: Owner::Node(node),
        account: NODE_ACCOUNT.to_string(),
        rest,
        who: "this computer's node".to_string(),
    })
}

fn node_rest(app: &AppHandle, key: String) -> Option<Box<dyn VaultRest>> {
    match crate::node_mode(app)? {
        Mode::InProcess => Some(Box::new(InProcessRest {
            app: app.clone(),
            key: Zeroizing::new(key),
        })),
        Mode::Sidecar => Some(Box::new(HttpVaultRest {
            server: crate::node_origin(app)?.origin().ascii_serialization(),
            key: Zeroizing::new(key),
        })),
        Mode::Client => None,
    }
}

/// The node in process's vault REST, through its router in this process with the app's key.
struct InProcessRest {
    app: AppHandle,
    key: Zeroizing<String>,
}

impl InProcessRest {
    fn request(
        &self,
        method: &str,
        path: &str,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
    ) -> Result<(u16, Zeroizing<String>), ServerError> {
        let local = self
            .app
            .try_state::<crate::node::scheme::Local>()
            .ok_or_else(|| ServerError::Unreachable("the node is not in this process".to_string()))?;
        let node = local
            .node()
            .ok_or_else(|| ServerError::Unreachable("the node has not started".to_string()))?;
        let answered = node
            .request(method, path, &headers, body)
            .map_err(|err| ServerError::Unreachable(err.to_string()))?;
        let status = answered.status;
        let bytes = Zeroizing::new(
            answered
                .bytes()
                .map_err(|err| ServerError::Unreachable(err.to_string()))?,
        );
        Ok((status, Zeroizing::new(String::from_utf8_lossy(&bytes).into_owned())))
    }
}

impl InProcessRest {
    /// A JSON request to `path` (from `/rest/`) of the node in process, with the app's key.
    fn json(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        let mut headers = vec![
            ("Accept".to_string(), "application/json".to_string()),
            ("login_key".to_string(), self.key.to_string()),
        ];
        let bytes = match body {
            Some(body) => {
                headers.push(("Content-Type".to_string(), "application/json".to_string()));
                body.to_string().into_bytes()
            }
            None => Vec::new(),
        };
        let (status, text) = self.request(method, path, headers, bytes)?;
        answer(status, &text)
    }
}

impl VaultRest for InProcessRest {
    fn send(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        self.json(method, &format!("/rest/s1/vault{path}"), body)
    }

    fn send_rest(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ServerError> {
        self.json(method, &format!("/rest/s1/{}", path.trim_start_matches('/')), body)
    }
}

/// Sign the app in to its own node as `username` (with the second factor's `code` when the account has one), for a
/// device key the tools keep: `{signedIn: true}`, or `{signedIn: false, code, sendable}` when the node asks for a code.
///
/// # Errors
///
/// The node's refusal, or no node to sign in to.
pub(crate) fn node_sign_in(app: &AppHandle, username: &str, password: &str, code: &str) -> Result<Value, String> {
    let node = app
        .try_state::<Arc<NodeVault>>()
        .ok_or("The app's node has not started")?;
    let device = crate::client::device_name();
    let signed = match crate::node_mode(app) {
        Some(Mode::InProcess) => {
            let mut form = url::form_urlencoded::Serializer::new(String::new());
            form.append_pair("username", username)
                .append_pair("password", password)
                .append_pair("createLoginKey", "true")
                .append_pair("deviceName", &device);
            if !code.is_empty() {
                form.append_pair("code", code);
            }
            let body = Zeroizing::new(form.finish());
            let rest = InProcessRest {
                app: app.clone(),
                key: Zeroizing::new(String::new()),
            };
            let (status, text) = rest
                .request(
                    "POST",
                    "/rest/login",
                    vec![
                        ("Accept".to_string(), "application/json".to_string()),
                        (
                            "Content-Type".to_string(),
                            "application/x-www-form-urlencoded".to_string(),
                        ),
                    ],
                    body.as_bytes().to_vec(),
                )
                .map_err(|err| err.to_string())?;
            let value: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
            moqui_lib::remote_login::signed_in(status, &value, !code.is_empty()).map_err(|err| err.to_string())?
        }
        Some(Mode::Sidecar) => {
            let origin = crate::node_origin(app).ok_or("The node has not started")?;
            moqui_client::login::sign_in(
                &origin.origin().ascii_serialization(),
                username,
                password,
                code,
                &device,
            )
            .map_err(|err| err.to_string())?
        }
        _ => return Err("The app has no node of its own".to_string()),
    };
    match signed {
        SignIn::Key(key) => {
            node.keys
                .set(NODE_ACCOUNT, &key)
                .map_err(|err| format!("The key was not kept: {err}"))?;
            Ok(json!({ "signedIn": true }))
        }
        SignIn::Code(ask) => Ok(json!({ "signedIn": false, "code": ask.text,
            "sendable": ask.sendable.iter().map(|s| json!({ "id": s.id, "label": s.label })).collect::<Vec<_>>() })),
    }
}

/// A tools' call's answer, after the server refused the key: a revoked key is forgotten and the session locked.
pub(crate) fn checked<T>(host: &Host, answer: Result<T, String>) -> Result<T, String> {
    if answer
        .as_ref()
        .is_err_and(|err| *err == ServerError::Revoked.to_string())
    {
        host.revoked();
    }
    answer
}

/// Whether the account still has its key here, for device memory.
pub(crate) fn signed_in(host: &Host) -> bool {
    host.rest.is_some()
}

/// The device memory of the tools' account, through its server.
pub(crate) fn memory_server(host: &Host) -> Result<Box<dyn MemoryServer + '_>, String> {
    host.memory().map(|memory| Box::new(memory) as Box<dyn MemoryServer>)
}
