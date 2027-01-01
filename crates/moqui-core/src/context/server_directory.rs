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

//! A directory of this server that a person names by its full path: a root of Dev AIDE (`store#Root`), the folder of a
//! wiki space (`WikiServices.create#WikiSpace`) or that of a drive (`FileServices.create#Drive`). The process reaches it or it does not: a directory with no rights to
//! it, or outside a sandbox the process is in (the desktop app's Flatpak), is refused with what the system says, as one
//! that is not there is.

use std::collections::BTreeMap;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use moqui_lib::error::Error as LibError;
use moqui_lib::fs_link::plain_path;
use moqui_lib::object::{to_plain_string, Value};

use crate::entity::EntityFacade;

/// The directories and files of a runtime that are the server's own, relative to it: the database and its saved copies
/// (`save`), the logs, the transaction log, temporary files, the generated secrets (`.env`, and any copy of it beside
/// it), the certificates, the SFTP root, what terminals showed (`terminal`, which only its owner plays), the repositories
/// the server keeps and the exports of drives and repositories (`git`, `git-export`, `drive-export`, which have readers of
/// their own), and the installed programs (`install`, `opensearch`).
pub const PRIVATE_RUNTIME: &[&str] = &[
    "db",
    "log",
    "txlog",
    "tmp",
    ".env",
    "cert",
    "save",
    "sftp",
    "terminal",
    "git",
    "git-export",
    "drive-export",
    "install",
    "opensearch",
];

/// Why a path is not a directory to use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DirectoryProblem {
    /// Nothing, or a path relative to nobody knows what.
    NotFullPath,
    /// The system's reason: nothing there, or no right to read it.
    Unreadable {
        path: String,
        reason: String,
    },
    NotDirectory {
        path: String,
    },
    /// A `#` ends a location where it is read.
    HasHash {
        path: String,
    },
    /// In a place of the runtime that is the server's own.
    Private {
        path: String,
    },
    /// The runtime is in it.
    HoldsRuntime {
        path: String,
    },
}

impl DirectoryProblem {
    /// The message with `${path}` and `${reason}` for their values, as it is localized.
    #[must_use]
    pub fn template(&self) -> &'static str {
        match self {
            Self::NotFullPath => "Give the full path of a directory on this server",
            Self::Unreadable { .. } => "${path}: ${reason}",
            Self::NotDirectory { .. } => "${path} is not a directory",
            Self::HasHash { .. } => "${path} has a # in it, which no location of a file may have",
            Self::Private { .. } => "${path} is the server's own",
            Self::HoldsRuntime { .. } => "${path} holds the server's own files: choose a directory without them",
        }
    }

    fn path(&self) -> &str {
        match self {
            Self::NotFullPath => "",
            Self::Unreadable { path, .. }
            | Self::NotDirectory { path }
            | Self::HasHash { path }
            | Self::Private { path }
            | Self::HoldsRuntime { path } => path,
        }
    }

    fn reason(&self) -> &str {
        match self {
            Self::Unreadable { reason, .. } => reason,
            _ => "",
        }
    }
}

impl fmt::Display for DirectoryProblem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unreadable { path, reason } => write!(f, "{path}: {reason}"),
            _ => f.write_str(&self.template().replace("${path}", self.path())),
        }
    }
}

/// The canonical path of the directory at the full path `given`, which this process can list.
///
/// # Errors
///
/// A path that is not a full one, is not there, is no directory or cannot be read.
pub fn server_directory(given: &str) -> Result<PathBuf, DirectoryProblem> {
    let given = Path::new(given.trim());
    if !given.is_absolute() {
        return Err(DirectoryProblem::NotFullPath);
    }
    let path = given.display().to_string();
    let unreadable = |err: std::io::Error| DirectoryProblem::Unreadable {
        path: path.clone(),
        reason: err.to_string(),
    };
    let canonical = given.canonicalize().map_err(unreadable)?;
    if !canonical.is_dir() {
        return Err(DirectoryProblem::NotDirectory { path });
    }
    // found by its name and yet not to be listed: said now, not at its first use
    std::fs::read_dir(&canonical).map_err(unreadable)?;
    Ok(canonical)
}

/// The path, with its links resolved, and the `file:` location of the directory at the full path `given`, for files that
/// people read and write through the server. The location has a `/` at its end, which says it is a directory whatever its
/// name is. Not one of the places of `runtime`
/// that are the server's own, its conf among them, nor one with the runtime in it.
///
/// # Errors
///
/// As [`server_directory`], and for a place that is not for that.
pub fn server_directory_location(given: &str, runtime: &Path) -> Result<(String, String), DirectoryProblem> {
    let canonical = server_directory(given)?;
    let path = given.trim().to_string();
    let runtime = runtime.canonicalize().unwrap_or_else(|_| runtime.to_path_buf());
    if runtime.starts_with(&canonical) {
        return Err(DirectoryProblem::HoldsRuntime { path });
    }
    if let Some(top) = canonical
        .strip_prefix(&runtime)
        .ok()
        .and_then(|inside| inside.components().next())
    {
        let top = top.as_os_str().to_string_lossy();
        if top == "conf" || top.starts_with(".env") || PRIVATE_RUNTIME.contains(&top.as_ref()) {
            return Err(DirectoryProblem::Private { path });
        }
    }
    let plain = plain_path(&canonical);
    let Some(text) = plain.to_str() else {
        return Err(DirectoryProblem::Unreadable {
            path,
            reason: "its name is not UTF-8".to_string(),
        });
    };
    if text.contains('#') {
        return Err(DirectoryProblem::HasHash { path });
    }
    let slashed = if cfg!(windows) {
        text.replace('\\', "/")
    } else {
        text.to_string()
    };
    let location = format!("file:{}/", slashed.trim_end_matches('/'));
    Ok((text.to_string(), location))
}

pub(crate) fn register(map: &mut BTreeMap<&'static str, crate::extension::RustServiceFn>) -> Result<(), String> {
    crate::rust_service!(map, check_server_directory)
}

type Map = BTreeMap<String, Value>;

/// `org.moqui.resource.FileServices.check#ServerDirectory`: the location, or the problem as a message to localize.
fn check_server_directory(params: &Map, _: &EntityFacade) -> Result<Map, LibError> {
    let factory = super::ExecutionContext::with_current(|ec| Arc::clone(ec.factory()))
        .ok_or_else(|| LibError::new("check#ServerDirectory needs an execution context"))?;
    let given = params.get("path").map(to_plain_string).unwrap_or_default();
    Ok(match server_directory_location(&given, factory.runtime_dir()) {
        Ok((path, location)) => Map::from([
            ("path".into(), Value::string(path)),
            ("location".into(), Value::string(location)),
        ]),
        Err(problem) => Map::from([
            ("problem".into(), Value::string(problem.template())),
            ("problemPath".into(), Value::string(problem.path())),
            ("problemReason".into(), Value::string(problem.reason())),
        ]),
    })
}

#[cfg(test)]
#[path = "server_directory_tests.rs"]
mod tests;
