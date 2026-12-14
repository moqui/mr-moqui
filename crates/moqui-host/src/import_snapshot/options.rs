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

//! Keep secrets off the command line. Only the operator selects a connection or a journal.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{IsTerminal, Read};
use std::path::{Path, PathBuf};

use moqui_core::driver::ConfDb;
use moqui_core::entity::crypto::CryptConfig;
use moqui_lib::error::Error;
use serde_json::Value;
use zeroize::Zeroizing;

pub(super) struct Options {
    pub content_index: Option<PathBuf>,
    pub owner_as_of: Option<i64>,
    pub set: String,
    pub snapshot: String,
    pub source: PathBuf,
    pub journal: PathBuf,
    pub operator: String,
    pub create: bool,
    pub page_size: usize,
    pub interrupt_after: Option<usize>,
}

pub(super) fn parse(args: &[String]) -> Result<Options, Error> {
    let usage = || crate::usage::command_usage("import-snapshot");
    let mut args = args.iter().map(String::as_str);
    let mut flags = BTreeMap::new();
    let mut create = false;
    while let Some(flag) = args.next() {
        if flag == "--create" && !create {
            create = true;
            continue;
        }
        let value = args
            .next()
            .filter(|value| !value.starts_with("--") && !value.trim().is_empty())
            .ok_or_else(usage)?;
        if flags.insert(flag, value).is_some() {
            return Err(usage());
        }
    }
    let mut take = |name: &str| flags.remove(name).map(str::to_string).ok_or_else(usage);
    let set = take("--set")?;
    let source = PathBuf::from(take("--source")?);
    let snapshot = take("--snapshot")?;
    let journal = PathBuf::from(take("--journal")?);
    let operator = take("--operator")?;
    let owner_as_of = if set == "java-owners" {
        Some(
            take("--owner-as-of")?
                .parse::<i64>()
                .ok()
                .and_then(|ms| ms.checked_mul(1000))
                .ok_or_else(usage)?,
        )
    } else {
        None
    };
    let content_index = if set == "java-content" {
        flags.remove("--content-index").map(PathBuf::from)
    } else {
        None
    };
    let number = |value: &str| value.parse::<usize>().ok().filter(|n| *n > 0).ok_or_else(usage);
    let page_size = number(flags.remove("--page-size").unwrap_or("512"))?;
    let interrupt_after = flags.remove("--interrupt-after-page").map(number).transpose()?;
    if !flags.is_empty()
        || page_size > moqui_tools::etl::snapshot::source::MAX_PAGE_SIZE
        || !matches!(
            set.as_str(),
            "fixture"
                | "java-proof"
                | "java-grants"
                | "java-classifications"
                | "java-events"
                | "java-aliases"
                | "java-party-points"
                | "java-party-facts"
                | "java-facility-links"
                | "java-party-contacts"
                | "java-store-policies"
                | "java-invoices"
                | "java-payments"
                | "java-content"
                | "java-notes"
                | "java-orders"
                | "java-owners"
                | "java-marketing"
                | "java-business-roles"
                | "java-people"
                | "java-asset-links"
                | "java-work-assignments"
                | "java-work-links"
                | "java-merchandising"
                | "java-store-links"
                | "java-catalog-links"
        )
        || source == journal
    {
        return Err(usage());
    }
    Ok(Options {
        content_index,
        owner_as_of,
        set,
        source,
        snapshot,
        journal,
        operator,
        create,
        page_size,
        interrupt_after,
    })
}

pub(super) fn password() -> Result<Zeroizing<String>, Error> {
    let stdin = std::io::stdin();
    if stdin.is_terminal() {
        return Err(Error::new("Supply the operator password over a private pipe on stdin"));
    }
    let mut secret = Zeroizing::new(String::new());
    stdin
        .read_line(&mut secret)
        .map_err(|_| Error::new("Cannot read the operator password"))?;
    while secret.ends_with(['\r', '\n']) {
        secret.pop();
    }
    if secret.is_empty() {
        return Err(Error::new("Missing operator password on stdin"));
    }
    Ok(secret)
}

pub(super) fn private_file(path: &Path) -> Result<File, Error> {
    let file = File::open(path).map_err(|err| Error::new("Cannot open private import file").with_source(err))?;
    let meta = file
        .metadata()
        .map_err(|err| Error::new("Cannot inspect private import file").with_source(err))?;
    if !meta.is_file() {
        return Err(Error::new("An import file must be a regular file"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err(Error::new("Set import file permissions to 0600"));
        }
    }
    Ok(file)
}

pub(super) fn source(path: &Path, snapshot: &str) -> Result<(ConfDb, Option<CryptConfig>), Error> {
    let mut text = Zeroizing::new(String::new());
    private_file(path)?
        .take(65_537)
        .read_to_string(&mut text)
        .map_err(|_| Error::new("Cannot read source settings"))?;
    if text.len() > 65_536 {
        return Err(Error::new("Source settings exceed 64 KiB"));
    }
    decode(&text, snapshot)
}

fn decode(text: &str, snapshot: &str) -> Result<(ConfDb, Option<CryptConfig>), Error> {
    let invalid = || Error::new("Invalid snapshot source settings");
    let mut settings: Value = serde_json::from_str(text).map_err(|_| invalid())?;
    let read =
        |value: &mut Value, name: &str, required: bool| match value.as_object_mut().and_then(|obj| obj.remove(name)) {
            Some(Value::String(text)) if !required || !text.trim().is_empty() => Ok(text),
            None if !required => Ok(String::new()),
            _ => Err(invalid()),
        };
    if read(&mut settings, "snapshot", true)? != snapshot {
        return Err(Error::new("Source snapshot identity mismatch"));
    }
    let conf = ConfDb {
        db_type: read(&mut settings, "db_type", true)?,
        host: read(&mut settings, "host", true)?,
        port: if let Some(port) = settings["port"].as_u64() {
            settings["port"].take();
            port.to_string()
        } else {
            read(&mut settings, "port", false)?
        },
        database: read(&mut settings, "database", true)?,
        user: read(&mut settings, "user", true)?,
        password: read(&mut settings, "password", false)?,
        ssl_mode: read(&mut settings, "ssl_mode", false)?,
        ssl_root_cert: read(&mut settings, "ssl_root_cert", false)?,
        ..Default::default()
    };
    let crypt = if settings.get("crypt").is_some() {
        let c = &mut settings["crypt"];
        let config = CryptConfig {
            pass: read(c, "pass", true)?,
            salt: read(c, "salt", true)?,
            iterations: c["iterations"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|&n| n > 0)
                .ok_or_else(invalid)?,
            algorithm: read(c, "algorithm", true)?,
        };
        if c.as_object().is_none_or(|fields| fields.len() != 1) {
            return Err(invalid());
        }
        Some(config)
    } else {
        None
    };
    if settings
        .as_object()
        .is_none_or(|fields| fields.keys().any(|name| !matches!(name.as_str(), "port" | "crypt")))
    {
        return Err(invalid());
    }
    Ok((conf, crypt))
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;

pub(super) fn read_index(path: &Path) -> Result<Vec<u8>, Error> {
    const LIMIT: u64 = 64 * 1024 * 1024;
    let mut data = vec![];
    private_file(path)?
        .take(LIMIT + 1)
        .read_to_end(&mut data)
        .map_err(|_| Error::new("Cannot read content index"))?;
    if data.len() as u64 > LIMIT {
        return Err(Error::new("Content index exceeds 64 MiB"));
    }
    Ok(data)
}
