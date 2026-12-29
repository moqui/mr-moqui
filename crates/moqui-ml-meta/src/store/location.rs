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

//! What may be a catalog model's own files location (docs/ai/Built-In-Models.md, "Where a model's files are"): the
//! directory its files are read from and fetched into in place of the store's, which the sandboxed helper then reads.
//! The server checks an `LlmLocalModel.filesLocation` here (moqui-llm's `check_files_location` and
//! `files_location_for`), and the standalone helper a model's `files-location` in its settings (plans/archive/Candle-Vulkan.md
//! §6, RH3), with the same rules.

use std::path::{Path, PathBuf};

use super::{OwnLocation, Store};
use crate::catalog::Catalog;

/// The system's own trees, and the shared and temporary ones, a catalog model's files location may be neither in nor
/// above: Linux's and macOS's (whose `/etc`, `/var` and `/tmp` are under `/private`). `/var` is [`VAR_ALLOWED`]'s.
const SYSTEM_TREES: &[&str] = &[
    "/etc",
    "/proc",
    "/sys",
    "/dev",
    "/boot",
    "/run",
    "/usr",
    "/bin",
    "/sbin",
    "/root",
    "/tmp",
    "/private/etc",
    "/private/var",
    "/private/tmp",
    "/System",
    "/Library",
];

/// What of `/var` may hold a files location: an ostree system's homes and mounts (where its `/home`, `/mnt`, `/srv`,
/// `/opt` and `/media` lead), and each only where `/<name>` does lead there (elsewhere `/var/opt` holds GitLab's
/// secrets or SQL Server's data). Nothing else there may (`/var` itself, its system trees, and an ostree system's
/// `/var/roothome` and `/var/usrlocal`, which are its `/root` and `/usr/local`).
const VAR_ALLOWED: &[&str] = &["home", "mnt", "srv", "opt", "media"];

/// The system's library directories at the top of the file system.
const SYSTEM_LIBS: &[&str] = &["lib", "lib32", "lib64", "libx32"];

/// The directories of the users' homes (an ostree system's `/home` leads to `/var/home`).
const HOMES: &[&str] = &["/home", "/Users", "/var/home"];

/// Why `real`, a resolved directory, may not be a files location the helper reads and the store writes: `/`, a system
/// tree or one above it, `/var` but for [`VAR_ALLOWED`], a library directory, the homes' directory or a user's home
/// itself, a hidden directory anywhere under the homes (`~/.ssh`, `/home/.ecryptfs`) or a macOS user's `~/Library`,
/// and the same of `home` (the process's user's) when it is elsewhere, or one above it. `None` when it may.
pub fn denied(real: &Path, home: Option<&Path>) -> Option<String> {
    denied_with(real, home, &|name| {
        Path::new("/")
            .join(name)
            .canonicalize()
            .is_ok_and(|led| led == Path::new("/var").join(name))
    })
}

/// [`denied`], with `leads_to_var` saying whether `/<name>` leads to `/var/<name>` (an ostree system).
pub fn denied_with(real: &Path, home: Option<&Path>, leads_to_var: &dyn Fn(&str) -> bool) -> Option<String> {
    if real.parent().is_none() {
        return Some("is the whole file system".to_string());
    }
    if let Some(tree) = SYSTEM_TREES
        .iter()
        .map(Path::new)
        .find(|tree| real.starts_with(tree) || tree.starts_with(real))
    {
        return Some(format!("is in or holds the system's {}", tree.display()));
    }
    if let Ok(inside) = real.strip_prefix("/var") {
        let first = inside
            .components()
            .next()
            .map(|part| part.as_os_str().to_string_lossy().to_string());
        if !first
            .as_deref()
            .is_some_and(|first| VAR_ALLOWED.contains(&first) && leads_to_var(first))
        {
            return Some(
                "is in or holds the system's /var (of it only an ostree system's home, mnt, srv, opt and media, where \
                 /home, /mnt, /srv, /opt and /media lead, may)"
                    .to_string(),
            );
        }
    }
    let top = real
        .components()
        .nth(1)
        .map(|top| top.as_os_str().to_string_lossy().to_string());
    if top.as_deref().is_some_and(|top| SYSTEM_LIBS.contains(&top)) {
        return Some("is in the system's libraries".to_string());
    }
    let hidden = |inside: &Path| {
        inside
            .components()
            .any(|part| part.as_os_str().to_string_lossy().starts_with('.'))
    };
    for homes in HOMES.iter().map(Path::new) {
        if homes.starts_with(real) {
            return Some(format!(
                "is or holds all the users' home directories ({})",
                homes.display()
            ));
        }
        let Ok(inside) = real.strip_prefix(homes) else {
            continue;
        };
        // a hidden directory anywhere below the homes' directory (a user's `.ssh`, `/home/.ecryptfs`)
        if hidden(inside) {
            return Some("is in a hidden directory of the users' home directories".to_string());
        }
        let mut parts = inside.components();
        let user = parts.next();
        let below: PathBuf = parts.collect();
        if below.as_os_str().is_empty() {
            return Some("is a user's home directory".to_string());
        }
        if homes == Path::new("/Users") && below.starts_with("Library") {
            return Some(format!(
                "is in the Library of {}",
                user.map(|user| user.as_os_str().to_string_lossy().to_string())
                    .unwrap_or_default()
            ));
        }
    }
    if let Some(home) = home.filter(|home| home.parent().is_some()) {
        if home.starts_with(real) {
            return Some(format!(
                "is the server user's home directory {} or holds it",
                home.display()
            ));
        }
        if real.strip_prefix(home).is_ok_and(hidden) {
            return Some(format!(
                "is in a hidden directory of the server user's home directory {}",
                home.display()
            ));
        }
    }
    None
}

/// The process's user's home directory, resolved.
pub fn home_dir() -> Option<PathBuf> {
    std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
        .map(|home| home.canonicalize().unwrap_or(home))
}

/// `text`, a catalog model's own files location, checked and resolved (symbolic links followed): what the store reads
/// the model's files from and writes its download to, and the helper may read. It must be an absolute path to an
/// existing directory, and either in `models_location` (which the helper reads and the store writes already) or not
/// [`denied`] (the system's trees, the temporary ones, the homes and the user's hidden ones), and, for a server, not
/// its runtime directory `runtime`, above it or in it other than in `models_location` (the runtime's conf, database
/// and `.env` stay out of the helper's reach). `let_in` lets a resolved directory past [`denied`] (a test's scratch
/// directory, under `/tmp`). [`Store::check_files_use`] is what the store needs of it besides.
///
/// # Errors
///
/// Why the location is refused, naming it.
pub fn check_files_location(
    text: &str,
    runtime: Option<&Path>,
    models_location: &Path,
    let_in: &dyn Fn(&Path) -> bool,
) -> Result<PathBuf, String> {
    let text = text.trim();
    let given = Path::new(text);
    if !given.is_absolute() {
        return Err(format!("the files location {text:?} is not an absolute path"));
    }
    let real = given
        .canonicalize()
        .map_err(|error| format!("the files location {text} is not there: {error}"))?;
    if !real.is_dir() {
        return Err(format!("the files location {text} is not a directory"));
    }
    let shown = if real == given {
        text.to_string()
    } else {
        format!("{text} ({})", real.display())
    };
    let models = models_location
        .canonicalize()
        .unwrap_or_else(|_| models_location.to_path_buf());
    let in_models = (real.starts_with(&models) && real != models) || let_in(&real);
    if real.parent().is_none() {
        return Err(format!("the files location {shown} is the whole file system"));
    }
    if let Some(runtime) = runtime {
        let runtime = runtime.canonicalize().unwrap_or_else(|_| runtime.to_path_buf());
        if runtime.starts_with(&real) || (real.starts_with(&runtime) && !real.starts_with(&models)) {
            return Err(format!(
                "the files location {shown} is the runtime directory {}, holds it or is in it outside {}: its conf, \
                 database and .env stay out of the model helper's reach",
                runtime.display(),
                models.display()
            ));
        }
    }
    if !in_models {
        if let Some(why) = denied(&real, home_dir().as_deref()) {
            return Err(format!("the files location {shown} {why}"));
        }
    }
    Ok(real)
}

/// `real`, a files location [`check_files_location`] passed, as catalog model `id`'s of `catalog` in `store`: what the
/// store needs of it ([`Store::check_files_use`]: clear of the store's other models and of the other models' own
/// locations), and its disk, `mount` saying whether it is a mount point now: `mounted` `None` as it is set (that is
/// recorded), `Some(was)` as a row is taken (one that was a mount point when it was set is refused while nothing is
/// mounted on it, an unmounted disk's empty directory).
///
/// # Errors
///
/// Why the location is refused, naming it.
pub fn own_location(
    id: &str,
    real: PathBuf,
    mounted: Option<bool>,
    mount: bool,
    store: &Store,
    catalog: &Catalog,
) -> Result<OwnLocation, String> {
    store.check_files_use(id, &real, |other| catalog.get(other).is_some())?;
    if mounted == Some(true) && !mount {
        return Err(format!(
            "the files location {} was another disk's mount point when it was set, and nothing is mounted on it now",
            real.display()
        ));
    }
    Ok(OwnLocation {
        dir: real,
        mount: mounted.unwrap_or(mount),
    })
}

#[cfg(test)]
#[path = "location_tests.rs"]
mod tests;
