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
//! (plans/Sealed-Secrets.md §3.7 "No setting that an administrator can change at runtime names a path the server writes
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
        return Err(format!("{name} is a path, not a name: an absolute path comes from the conf only"));
    }
    let plain = name.split('/').all(|part| !part.is_empty() && part != "." && part != "..");
    if !plain || !path.components().all(|part| matches!(part, Component::Normal(_))) {
        return Err(format!("{name} is not a name under its directory: it has a part that leaves it"));
    }
    Ok(root.join(path))
}

#[cfg(test)]
#[path = "write_root_tests.rs"]
mod tests;
