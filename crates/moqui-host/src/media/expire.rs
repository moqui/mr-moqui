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

//! The daily sweep of media files (`expire#MediaVariants`, plans/archive/Media.md §2.3): variants and thumbnails past
//! `media@variant-days`, temporary names a crash left in the variants' folders, and job directories a stopped server
//! left under the helpers' roots. The helpers may write under their roots, so a link one plants there must never take
//! the sweep elsewhere: every entry is read with `symlink_metadata`, a link is passed over and never followed, and only
//! the names this module makes are removed (`w<N>` roots holding `job-*` directories; `<2 hex>` folders holding
//! variants named by their key). The same file in a build with the `media` feature and without it.

use std::path::Path;
use std::time::SystemTime;

/// The mark of a variant's temporary name.
pub(crate) const PART: &str = ".part-";

/// Whether `name` is a variant's file name: 40 lowercase hex digits, a dot and an extension of letters and digits.
pub(crate) fn variant_name(name: &str) -> bool {
    let Some((key, extension)) = name.split_once('.') else {
        return false;
    };
    key.len() == 40
        && key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && (1..=8).contains(&extension.len())
        && extension
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
}

/// A real directory (not a link to one), modified before `before` when that is asked.
fn directory(path: &Path) -> Option<SystemTime> {
    let meta = std::fs::symlink_metadata(path).ok()?;
    meta.file_type()
        .is_dir()
        .then(|| meta.modified().unwrap_or(SystemTime::UNIX_EPOCH))
}

/// The entries of the real directory `dir`, by name; none for a link or what is not there.
fn entries(dir: &Path) -> Vec<(String, std::path::PathBuf)> {
    if directory(dir).is_none() {
        return Vec::new();
    }
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    read.filter_map(Result::ok)
        .map(|entry| (entry.file_name().to_string_lossy().into_owned(), entry.path()))
        .collect()
}

/// Removes the `job-*` directories modified before `before` under the helpers' roots in `base` (`w<N>`, and `base`
/// itself, where jobs were made before the roots were per worker): how many. A link is passed over.
pub(crate) fn sweep_jobs(base: &Path, before: SystemTime) -> usize {
    let mut removed = 0;
    let mut roots = vec![base.to_path_buf()];
    for (name, path) in entries(base) {
        let worker = name
            .strip_prefix('w')
            .is_some_and(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()));
        if worker && directory(&path).is_some() {
            roots.push(path);
        }
    }
    for root in roots {
        for (name, path) in entries(&root) {
            if !name.starts_with("job-") {
                continue;
            }
            match directory(&path) {
                Some(modified) if modified < before => match std::fs::remove_dir_all(&path) {
                    // remove_dir_all removes a link inside as the link, never what it names
                    Ok(()) => removed += 1,
                    Err(error) => tracing::warn!("A media job directory {} was not removed: {error}", path.display()),
                },
                _ => {}
            }
        }
    }
    removed
}

/// Removes, under the local variants' folder `root`, the variants modified before `before` and the temporary names
/// modified before `parts_before`, and the `<2 hex>` folders left empty: how many files. A link is passed over.
pub(crate) fn sweep_variants(root: &Path, before: SystemTime, parts_before: SystemTime) -> usize {
    let mut removed = 0;
    for (shard, folder) in entries(root) {
        let is_shard = shard.len() == 2
            && shard
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte));
        if !is_shard || directory(&folder).is_none() {
            continue;
        }
        let mut left = 0;
        for (name, path) in entries(&folder) {
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let modified = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            let old = meta.file_type().is_file()
                && if name.contains(PART) {
                    modified < parts_before
                } else {
                    variant_name(&name) && modified < before
                };
            if !old {
                left += 1;
                continue;
            }
            match std::fs::remove_file(&path) {
                Ok(()) => removed += 1,
                Err(error) => {
                    left += 1;
                    tracing::warn!("A media variant {} was not removed: {error}", path.display());
                }
            }
        }
        if left == 0 {
            if let Err(error) = std::fs::remove_dir(&folder) {
                tracing::debug!("A media variants' folder {} was not removed: {error}", folder.display());
            }
        }
    }
    removed
}

// Every test of the sweep plants a symlink, so the module is unix only (on Windows its imports and helpers go unused).
#[cfg(all(test, unix))]
#[path = "expire_tests.rs"]
mod tests;
