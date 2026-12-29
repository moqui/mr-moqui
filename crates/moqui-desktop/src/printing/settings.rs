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

//! Local workstation settings and automatic submission receipts, isolated by account. No document
//! bytes, file paths, URLs or credentials are kept. Interrupted submissions require an explicit reprint.

use super::{identifier, submit, Request, Spooler, UNCERTAIN};
use serde_json::{json, Value};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub(super) struct State {
    file: PathBuf,
    data: Value,
}

pub(super) fn destination(data: &Value) -> Result<&str, String> {
    match data["destination"].as_str() {
        Some(dest @ ("" | "desktop" | "none")) => Ok(dest),
        Some(dest) if dest.strip_prefix("network:").is_some_and(identifier) => Ok(dest),
        _ => Err("Invalid purchase destination".into()),
    }
}

pub(super) fn selection(data: &Value, installed: &[String]) -> Result<Value, String> {
    let mut settings = json!({"destination":destination(data)?, "zpl":data["zpl"] == true,
        "automatic":data["automatic"] == true});
    for role in ["main", "label"] {
        if !data[role].is_null()
            && !installed
                .iter()
                .any(|name| data[role] == *name && !name.chars().any(char::is_control))
        {
            return Err(format!("Choose an installed {role} printer"));
        }
        settings[role] = data[role].clone();
    }
    if (settings["zpl"] == true || settings["automatic"] == true) && settings["label"].is_null() {
        return Err("Choose a Label printer first".into());
    }
    Ok(settings)
}

impl State {
    pub(super) fn load(dir: &Path, account: &str) -> Result<Self, String> {
        let file = dir.join(format!("{account}.json"));
        let data = match std::fs::read(&file) {
            Ok(bytes) => serde_json::from_slice::<Value>(&bytes).map_err(|_| "Invalid printer settings")?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => json!({
                "settings":{"main":null,"label":null,"zpl":false,"automatic":false,"destination":""},
                "receipts":{}
            }),
            Err(_) => return Err("Cannot read printer settings".into()),
        };
        if !data["settings"].is_object() || !data["receipts"].is_object() {
            return Err("Invalid printer settings".into());
        }
        Ok(Self { file, data })
    }

    fn save(&self) -> Result<(), String> {
        let write = || -> io::Result<()> {
            if let Some(dir) = self.file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let part = self.file.with_extension("part");
            let mut options = std::fs::OpenOptions::new();
            options.write(true).create(true).truncate(true);
            #[cfg(unix)]
            std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
            let mut handle = options.open(&part)?;
            handle.write_all(&serde_json::to_vec(&self.data)?)?;
            handle.sync_all()?;
            drop(handle);
            std::fs::rename(part, &self.file)
        };
        write().map_err(|_| "Cannot save workstation printer settings".into())
    }

    pub(super) fn settings(&self) -> Value {
        let mut settings = self.data["settings"].clone();
        settings["formats"] = json!({"main":["pdf"],"label":["pdf","png"]});
        if settings["zpl"] == true {
            settings["formats"]["label"] = json!(["pdf", "png", "zpl"]);
        }
        settings
    }

    pub(super) fn configure(&mut self, settings: Value) -> Result<Value, String> {
        self.data["settings"] = settings;
        self.save()?;
        Ok(self.settings())
    }

    pub(super) fn set_destination(&mut self, data: &Value) -> Result<Value, String> {
        self.data["settings"]["destination"] = json!(destination(data)?);
        self.save()?;
        Ok(self.settings())
    }

    pub(super) fn print(
        &mut self,
        spooler: &impl Spooler,
        job: &Request,
        fetch: impl FnOnce(&str) -> Result<Vec<u8>, String>,
        confirm: impl FnOnce() -> Result<(), String>,
    ) -> Result<Value, String> {
        let key = moqui_lib::json::canonical_sha256(&json!(job.item));
        if job.automatic {
            if let Some(receipt) = self.data["receipts"].get(&key) {
                return Ok(json!({"status":if receipt == false {"uncertain"} else {"duplicate"},
                    "jobId":receipt.as_str()}));
            }
            if self.data["settings"]["automatic"] != true {
                return Err("Automatic desktop printing is disabled".into());
            }
        }
        let document = fetch(&job.path)?;
        let mut reserved = false;
        let result = submit(spooler, &self.settings(), job, &document, || {
            confirm()?;
            if job.automatic {
                self.data["receipts"][&key] = json!(false);
                self.save()?;
                reserved = true;
            }
            Ok(())
        });
        if reserved {
            match &result {
                Ok(id) => self.data["receipts"][&key] = json!(id),
                Err(error) if error.starts_with(UNCERTAIN) => (),
                Err(_) => {
                    if let Some(items) = self.data["receipts"].as_object_mut() {
                        items.remove(&key);
                    }
                }
            }
            // If the receipt cannot be updated, the durable reservation still prevents a replay.
            if let Err(error) = self.save() {
                tracing::warn!("Failed to update desktop print receipt: {error}");
            }
        }
        Ok(json!({"status":"submitted","jobId":result?}))
    }
}

#[cfg(test)]
#[path = "settings_tests.rs"]
mod tests;
