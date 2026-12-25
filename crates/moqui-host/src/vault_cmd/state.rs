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

//! What `moqui vault` remembers between runs (plans/archive/Vault-Instances.md §9, decision (d)): for each server and vault,
//! the highest key version and member-list revision its client accepted and the hash of that member list, and the
//! highest revision of each item it opened, as the item's body holds it. The next open hands them to the vault module,
//! which refuses a chain that does not hold that entry with that member list (a rollback, or a fork however high it
//! goes) and an older body of an item. `forget-seen` starts a vault again, on the person's word that its server was
//! restored from a backup. Kept in `~/.config/moqui/vault/state.json` (or under
//! `XDG_CONFIG_HOME`), readable by its owner only. It holds no key and no secret.

use std::path::{Path, PathBuf};

use moqui_lib::error::Error;
use serde_json::{json, Value};

/// The state file.
pub(crate) fn state_file() -> Result<PathBuf, Error> {
    let config = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .filter(|dir| dir.is_absolute())
        .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config")))
        .ok_or_else(|| Error::new("no HOME to keep the vault state in"))?;
    Ok(config.join("moqui/vault/state.json"))
}

/// The remembered state of each server's vaults.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct State {
    servers: serde_json::Map<String, Value>,
}

impl State {
    /// The file's state; none yet, or a file that does not read, is an empty state (logged), so a lost file costs only
    /// the memory, never the vault.
    pub(crate) fn read(path: &Path) -> State {
        let Ok(text) = std::fs::read_to_string(path) else {
            return State::default();
        };
        match serde_json::from_str::<Value>(&text) {
            Ok(Value::Object(servers)) => State { servers },
            _ => {
                tracing::error!("vault state {} does not read; starting with none", path.display());
                State::default()
            }
        }
    }

    fn vault(&self, server: &str, vault_id: &str) -> Option<&Value> {
        self.servers.get(server).and_then(|vaults| vaults.get(vault_id))
    }

    fn vault_mut(&mut self, server: &str, vault_id: &str) -> Option<&mut serde_json::Map<String, Value>> {
        let vaults = self.servers.entry(server.to_string()).or_insert_with(|| json!({}));
        let vault = vaults
            .as_object_mut()?
            .entry(vault_id.to_string())
            .or_insert_with(|| json!({}));
        vault.as_object_mut()
    }

    /// What is remembered of `vault_id`'s member list on `server`, in the vault module's shape (`remembered`), or null.
    pub(crate) fn remembered(&self, server: &str, vault_id: &str) -> Value {
        self.vault(server, vault_id)
            .and_then(|vault| vault.get("chain"))
            .cloned()
            .unwrap_or(Value::Null)
    }

    /// The highest revision of `item_id` opened, as its body holds it.
    pub(crate) fn item(&self, server: &str, vault_id: &str, item_id: &str) -> Option<u64> {
        self.vault(server, vault_id)?.get("items")?.get(item_id)?.as_u64()
    }

    /// Keeps the revision of an item opened: never lower than what is kept. Whether it changed.
    pub(crate) fn raise_item(&mut self, server: &str, vault_id: &str, item_id: &str, revision: u64) -> bool {
        if self
            .item(server, vault_id, item_id)
            .is_some_and(|kept| kept >= revision)
        {
            return false;
        }
        let items = self
            .vault_mut(server, vault_id)
            .map(|vault| vault.entry("items").or_insert_with(|| json!({})));
        if let Some(items) = items.and_then(Value::as_object_mut) {
            items.insert(item_id.to_string(), json!(revision));
        }
        true
    }

    /// Forgets what is remembered of `vault_id`. Whether there was anything.
    pub(crate) fn forget(&mut self, server: &str, vault_id: &str) -> bool {
        self.servers
            .get_mut(server)
            .and_then(Value::as_object_mut)
            .is_some_and(|vaults| vaults.remove(vault_id).is_some())
    }

    /// Keeps what the module answered to remember: never lower than what is kept (the module refused a lower one).
    pub(crate) fn remember(&mut self, server: &str, vault_id: &str, remembered: &Value) {
        let key = |r: &Value| (r["version"].as_u64().unwrap_or(0), r["revision"].as_u64().unwrap_or(0));
        let kept = self.remembered(server, vault_id);
        if !kept.is_null() && key(&kept) > key(remembered) {
            return;
        }
        if let Some(vault) = self.vault_mut(server, vault_id) {
            vault.insert("chain".to_string(), remembered.clone());
        }
    }

    /// Writes the state, readable by its owner only.
    pub(crate) fn write(&self, path: &Path) -> Result<(), Error> {
        let text = serde_json::to_string_pretty(&Value::Object(self.servers.clone()))
            .map_err(|err| Error::new(format!("vault state: {err}")))?;
        let written = path.parent().map_or(Ok(()), make_dir).and_then(|()| {
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(path)?;
            // a file made before, or by another tool, is its owner's alone too
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
            }
            std::io::Write::write_all(&mut file, text.as_bytes())
        });
        written.map_err(|err| Error::new(format!("vault state {}: {err}", path.display())))
    }
}

/// The state's directory, its owner's alone (0700) when this makes it.
fn make_dir(dir: &Path) -> std::io::Result<()> {
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(dir)
}

#[cfg(test)]
#[path = "state_tests.rs"]
mod tests;
