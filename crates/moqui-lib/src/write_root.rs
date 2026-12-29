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

//! A place the server writes, named at runtime: only a name under a fixed root the conf gives, never a path of its own
//! (plans/archive/Sealed-Secrets.md §3.7 "No setting that an administrator can change at runtime names a path the server writes
//! to"). A row, a job parameter or a form field gives a name; an absolute path comes from the conf file only.

use std::path::{Component, Path, PathBuf};

/// `root` joined with `name`, a relative path of plain parts: not empty, not absolute, no `..` or `.` part, no drive or
/// root, no backslash and no NUL, so it cannot leave `root`. The error says why the name is refused. A link already under
/// `root` is not followed here; the caller writes under a root the server owns.
///
/// # Errors
///
/// The reason `name` is not a name under a root.
pub fn name_under(root: &Path, name: &str) -> Result<PathBuf, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("the name is empty".to_string());
    }
    if name.contains('\\') || name.contains('\0') {
        return Err(format!("{name} is not a name: it holds a backslash or a NUL"));
    }
    let path = Path::new(name);
    if path.is_absolute() || name.starts_with('/') {
        return Err(format!(
            "{name} is a path, not a name: an absolute path comes from the conf only"
        ));
    }
    let plain = name
        .split('/')
        .all(|part| !part.is_empty() && part != "." && part != "..");
    if !plain || !path.components().all(|part| matches!(part, Component::Normal(_))) {
        return Err(format!(
            "{name} is not a name under its directory: it has a part that leaves it"
        ));
    }
    Ok(root.join(path))
}

/// Whether `place`, a path [`name_under`] gave under `root`, stays under `root` once links are followed: the deepest
/// part of it that exists, resolved, must be under `root` resolved, and `place` itself must not be a link. So a link a
/// writer put under the root (`runtime/export/out -> /etc`) does not carry a write out of it. Call it before making
/// the place's parent directories, which would be made through such a link.
///
/// # Errors
///
/// The place leaves the root through a link, or a part of it cannot be read.
pub fn resolved_under(root: &Path, place: &Path) -> Result<(), String> {
    let resolved_root = root
        .canonicalize()
        .map_err(|err| format!("{}: {err}", root.display()))?;
    if std::fs::symlink_metadata(place).is_ok_and(|meta| meta.file_type().is_symlink()) {
        return Err(format!("{} is a link", place.display()));
    }
    let mut existing = place;
    while !existing.exists() {
        match existing.parent() {
            Some(parent) => existing = parent,
            None => break,
        }
    }
    let resolved = existing
        .canonicalize()
        .map_err(|err| format!("{}: {err}", existing.display()))?;
    if !resolved.starts_with(&resolved_root) {
        return Err(format!(
            "{} leaves {} through a link (to {})",
            place.display(),
            root.display(),
            resolved.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
#[path = "write_root_tests.rs"]
mod tests;
