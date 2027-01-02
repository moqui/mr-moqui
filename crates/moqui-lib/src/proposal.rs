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
//! The hold of proposed code: text that somebody proposes and only tries (a service over proposed files in the sim, a
//! preview of a proposed screen) runs in the server before anyone approved it, so it reads no file but those of the
//! components, and nothing of what the server keeps from a script's writer: its secrets, its logs, its database's files, its
//! environment. [`enter`] holds this thread for as long as such code runs, with the code of others that it calls.
//!
//! Every file that the process reads for a script goes by [`crate::vfs`], the resource facade or a file source, and those ask
//! [`check`]. What reads a file or a secret by another way asks [`refuse`] or [`services_held`] where it is called.

use std::cell::RefCell;
use std::panic::{RefUnwindSafe, UnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Whether a file, by its path with links resolved, may be read.
pub type Files = Arc<dyn Fn(&Path) -> bool + Send + Sync + UnwindSafe + RefUnwindSafe>;

/// What a thread is held to.
#[derive(Clone)]
pub struct Hold {
    files: Files,
    services: bool,
}

thread_local! {
    static HOLDS: RefCell<Vec<Hold>> = const { RefCell::new(Vec::new()) };
}

/// Holds the thread until dropped.
#[must_use = "the hold ends when the guard drops"]
pub struct Held {
    depth: usize,
    _thread: std::marker::PhantomData<*const ()>,
}

impl Drop for Held {
    fn drop(&mut self) {
        let _ = HOLDS.try_with(|holds| holds.borrow_mut().truncate(self.depth));
    }
}

/// Hold this thread to the files that `files` lets it read, and with `services` to what a script may do alone: no service,
/// tool, SQL or value of the server's that reads past them. A hold within another adds to it.
pub fn enter(files: Files, services: bool) -> Held {
    carry(Hold { files, services })
}

/// Go on with the hold of another thread, for work that is handed over.
pub fn carry(hold: Hold) -> Held {
    HOLDS.with(|holds| {
        let mut holds = holds.borrow_mut();
        holds.push(hold);
        Held {
            depth: holds.len() - 1,
            _thread: std::marker::PhantomData,
        }
    })
}

/// The holds of this thread in one, for a thread that goes on with its work; `None` when it has none.
#[must_use]
pub fn current() -> Option<Hold> {
    let holds = HOLDS.with(|holds| holds.borrow().clone());
    match holds.as_slice() {
        [] => None,
        [one] => Some(one.clone()),
        _ => Some(Hold {
            services: holds.iter().any(|hold| hold.services),
            files: Arc::new(move |path| holds.iter().all(|hold| (hold.files)(path))),
        }),
    }
}

/// Whether this thread runs a service of proposed code, or one that such code called.
#[must_use]
pub fn services_held() -> bool {
    HOLDS.with(|holds| holds.borrow().iter().any(|hold| hold.services))
}

/// Refuse `what` in proposed code's services.
///
/// # Errors
///
/// The text for who wrote it, under the hold of services.
pub fn refuse(what: &str) -> Result<(), String> {
    if services_held() {
        return Err(format!("{what} is not available in a try of proposed code"));
    }
    Ok(())
}

/// Refuse to read the file or directory at `path` when this thread is held to others.
///
/// # Errors
///
/// `PermissionDenied`, with no word of whether it is there.
pub fn check(path: &Path) -> std::io::Result<()> {
    // off the thread-local's borrow while the filter looks at the disk
    let Some(hold) = current() else {
        return Ok(());
    };
    let resolved = resolved(path);
    if (hold.files)(&resolved) {
        return Ok(());
    }
    Err(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!("{} is not open to proposed code", path.display()),
    ))
}

/// `path` made absolute, its links resolved as far as it exists.
fn resolved(path: &Path) -> PathBuf {
    // the disk's own reading of `..` after a link, not the path's
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };
    if let Ok(found) = std::fs::canonicalize(&absolute) {
        return found;
    }
    let normal = crate::vfs::normalize(&absolute);
    let mut there = normal.as_path();
    let mut rest = Vec::new();
    while let (Some(name), Some(parent)) = (there.file_name(), there.parent()) {
        if let Ok(found) = std::fs::canonicalize(there) {
            return rest.iter().rev().fold(found, |path, name| path.join(name));
        }
        rest.push(name.to_os_string());
        there = parent;
    }
    normal
}

/// Whether a file's name is one that usually holds a secret, with what people add to one (`id_ed25519_work`,
/// `credentials-prod.json`, `.env-prod`, `api-token.txt`). A name that source has too (`CredentialServices.xml`,
/// `secrets.rs`) is not, nor the design tokens of a user interface (`design-tokens.json`).
#[must_use]
pub fn secret_name(path: &str) -> bool {
    let name = path.rsplit('/').next().unwrap_or(path).to_ascii_lowercase();
    let stem = name.trim_start_matches('.').split('.').next().unwrap_or_default();
    let extension = name.rsplit_once('.').filter(|(before, _)| !before.is_empty());
    let extension = extension.map(|(_, extension)| extension);
    let data = extension.is_none_or(|extension| {
        matches!(
            extension,
            "json" | "yml" | "yaml" | "toml" | "ini" | "properties" | "env" | "txt" | "bak" | "old"
        )
    });
    // an ordinary word may begin so (`.environment`, `id_rsan`), so what follows is no letter or digit
    let begins = |name: &str, with: &str| {
        name.strip_prefix(with)
            .is_some_and(|rest| !rest.starts_with(|next: char| next.is_ascii_alphanumeric()))
    };
    let words: Vec<&str> = stem.split(['-', '_', ' ']).collect();
    let secret = words.iter().enumerate().any(|(at, word)| {
        let before = at.checked_sub(1).map(|before| words[before]);
        match *word {
            "credential" | "credentials" | "secret" | "secrets" | "password" | "passwords" | "passwd" | "apikey" => {
                true
            }
            "token" | "tokens" => before != Some("design"),
            "key" => before == Some("api"),
            _ => false,
        }
    });
    let key = ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"]
        .iter()
        .any(|key| begins(stem, key));
    begins(&name, ".env")
        || (data && (key || secret))
        || matches!(
            name.as_str(),
            ".envrc" | ".netrc" | "_netrc" | ".pgpass" | ".npmrc" | ".git-credentials"
        )
        || extension.is_some_and(|extension| {
            matches!(
                extension,
                "pem" | "key" | "p12" | "pfx" | "jks" | "keystore" | "ppk" | "kdbx" | "env"
            )
        })
}

#[cfg(test)]
#[path = "proposal_tests.rs"]
mod tests;
