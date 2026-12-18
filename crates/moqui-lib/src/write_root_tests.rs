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

use std::path::{Path, PathBuf};

use super::name_under;

#[test]
fn a_name_is_joined_under_its_root_and_a_path_that_leaves_it_is_refused() {
    let root = Path::new("/srv/moqui/export");
    assert_eq!(
        name_under(root, "monthly").unwrap(),
        PathBuf::from("/srv/moqui/export/monthly")
    );
    assert_eq!(
        name_under(root, " a/b.zip ").unwrap(),
        PathBuf::from("/srv/moqui/export/a/b.zip")
    );
    for refused in [
        "",
        "  ",
        "/etc",
        "../x",
        "a/../../x",
        "./a",
        "a/./b",
        "a\\b",
        "a\0b",
        "a/..",
    ] {
        assert!(name_under(root, refused).is_err(), "{refused:?} is refused");
    }
}
