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

//! The `media` subcommand asked of a helper (`cargo test -p moqui-host --lib media::subcommand`): shell scripts play a
//! helper with it, one without it as moqui-gpl-helper says so, and one that fails another way.

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use super::missing;

/// A script `name` in a directory of its own that prints `said` and ends with `code`.
fn helper(dir: &Path, name: &str, said: &str, code: i32) -> PathBuf {
    let file = dir.join(name);
    std::fs::write(&file, format!("#!/bin/sh\nprintf '%s\\n' '{said}' >&2\nexit {code}\n")).unwrap();
    std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o755)).unwrap();
    file
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-media-subcommand-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn a_helper_with_the_subcommand_is_not_missing_it() {
    let dir = temp_dir("with");
    let file = helper(&dir, "moqui-gpl-helper", "Usage: moqui-gpl-helper media", 0);
    assert_eq!(missing(&file.to_string_lossy()), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_helper_without_the_subcommand_is_said_to_miss_it_until_it_is_replaced() {
    let dir = temp_dir("without");
    let file = helper(&dir, "moqui-gpl-helper", "Unrecognized argument: media", 1);
    let program = file.to_string_lossy().into_owned();
    let why = missing(&program).expect("missing");
    assert!(why.contains("has no media subcommand"), "{why}");
    assert!(why.contains(&program), "{why}");
    // asked again once the file changes: a helper built again with it
    std::fs::write(
        &file,
        "#!/bin/sh\necho 'Usage: moqui-gpl-helper media --root <root>'\nexit 0\n",
    )
    .unwrap();
    assert_eq!(missing(&program), None);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_helper_that_fails_another_way_or_is_not_there_is_left_to_the_pool() {
    let dir = temp_dir("other");
    let file = helper(&dir, "moqui-gpl-helper", "error while loading shared libraries", 127);
    assert_eq!(missing(&file.to_string_lossy()), None);
    assert_eq!(missing(&dir.join("not-there").to_string_lossy()), None);
    assert_eq!(missing("moqui-no-such-helper-on-the-path"), None);
    let _ = std::fs::remove_dir_all(&dir);
}
