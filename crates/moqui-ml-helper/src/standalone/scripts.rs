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

//! The framework's model scripts and catalog (`runtime/components/base/framework/ml`) carried in the binary
//! (plans/Candle-Vulkan.md §6, RH3; build.rs lists them), for a helper with no server to name its script directories.
//! A session reads its script and `ec.ml.require` its libraries as files, so they are written out once to
//! `<models location>/.scripts/ml-<hash of the files>/` (made aside and renamed into place, checked against the
//! binary's copy at each start), which the sandbox already lets the helper read; a binary with other scripts gets a
//! directory of its own. The store passes over hidden directories, and a model's files location may not be in one.

use std::path::{Path, PathBuf};

use moqui_ml_meta::catalog::Catalog;
use sha2::{Digest, Sha256};

include!(concat!(env!("OUT_DIR"), "/framework_ml.rs"));

/// Where the scripts are written in the models location.
pub const SCRIPTS_DIR: &str = ".scripts";

/// The catalog's name as the server knows it, for its messages.
pub const CATALOG_SOURCE: &str = "component://framework/ml/catalog.json";

/// The files carried, each by its path relative to the framework's `ml/` (`chat.js`, `lib/transformer.js`).
pub fn files() -> &'static [(&'static str, &'static [u8])] {
    FRAMEWORK_ML
}

/// The framework's catalog as carried. An entry that does not check is left out by the catalog, said in the log.
///
/// # Errors
///
/// The carried catalog does not read (a build from a broken checkout).
pub fn catalog() -> Result<Catalog, String> {
    let (_, bytes) = FRAMEWORK_ML
        .iter()
        .find(|(path, _)| *path == "catalog.json")
        .ok_or("the binary carries no framework catalog")?;
    let text = std::str::from_utf8(bytes).map_err(|error| format!("{CATALOG_SOURCE}: {error}"))?;
    Catalog::parse(text, CATALOG_SOURCE).map_err(|error| error.message)
}

/// The first 8 bytes of the SHA-256 of the files' paths and contents, in hex: the directory's name.
pub fn hash() -> String {
    let mut digest = Sha256::new();
    for (path, bytes) in FRAMEWORK_ML {
        digest.update(path.as_bytes());
        digest.update([0u8]);
        digest.update((bytes.len() as u64).to_le_bytes());
        digest.update(bytes);
    }
    digest
        .finalize()
        .iter()
        .take(8)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// The carried scripts as a directory under `models_location`: `.scripts/ml-<hash>`, written when it is not there or
/// does not hold exactly the binary's copy.
///
/// # Errors
///
/// A file or directory not written.
pub fn write_out(models_location: &Path) -> Result<PathBuf, String> {
    let parent = models_location.join(SCRIPTS_DIR);
    let target = parent.join(format!("ml-{}", hash()));
    if holds_them(&target) {
        return Ok(target);
    }
    let temp = parent.join(format!(".ml-{}.{}.tmp", hash(), std::process::id()));
    let _ = std::fs::remove_dir_all(&temp);
    std::fs::create_dir_all(&temp).map_err(|error| format!("{}: {error}", temp.display()))?;
    for (path, bytes) in FRAMEWORK_ML {
        let file = temp.join(path);
        if let Some(dir) = file.parent() {
            std::fs::create_dir_all(dir).map_err(|error| format!("{}: {error}", dir.display()))?;
        }
        std::fs::write(&file, bytes).map_err(|error| format!("{}: {error}", file.display()))?;
    }
    // a directory there that is not the binary's copy (changed by hand, cut short) goes first
    if target.exists() {
        std::fs::remove_dir_all(&target).map_err(|error| format!("{}: {error}", target.display()))?;
    }
    if let Err(error) = std::fs::rename(&temp, &target) {
        let _ = std::fs::remove_dir_all(&temp);
        // another helper made the same copy first
        if !holds_them(&target) {
            return Err(format!("{}: {error}", target.display()));
        }
    }
    Ok(target)
}

/// Whether `dir` holds the carried files as they are, and nothing else.
fn holds_them(dir: &Path) -> bool {
    let all_there = FRAMEWORK_ML
        .iter()
        .all(|(path, bytes)| std::fs::read(dir.join(path)).is_ok_and(|have| have == *bytes));
    all_there && count_files(dir) == Some(FRAMEWORK_ML.len())
}

/// The files under `dir`, `None` when it does not read.
fn count_files(dir: &Path) -> Option<usize> {
    let mut count = 0;
    for entry in std::fs::read_dir(dir).ok()? {
        let entry = entry.ok()?;
        let kind = entry.file_type().ok()?;
        if kind.is_dir() {
            count += count_files(&entry.path())?;
        } else {
            count += 1;
        }
    }
    Some(count)
}
