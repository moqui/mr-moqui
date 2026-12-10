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

//! The helper's program looked for (moved from moqui-channels' Meshtastic driver with the code).

use super::*;

#[test]
fn the_helper_is_looked_for_beside_the_server_then_on_the_path_and_a_configured_one_used_as_it_is() {
    let dir = std::env::temp_dir().join(format!("moqui-helper-lookup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(format!("moqui{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&exe, b"").unwrap();
    // not beside the server: the name alone, which the spawn finds on the PATH
    assert_eq!(helper_program("", GPL_HELPER, Some(&exe)), GPL_HELPER);
    assert_eq!(helper_program(GPL_HELPER, GPL_HELPER, None), GPL_HELPER);
    // beside the server: that one, for the default and for an empty setting
    let beside = dir.join(format!("{GPL_HELPER}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&beside, b"#!/bin/sh\n").unwrap();
    let found = beside.to_string_lossy().into_owned();
    assert_eq!(helper_program(GPL_HELPER, GPL_HELPER, Some(&exe)), found);
    assert_eq!(helper_program("  ", GPL_HELPER, Some(&exe)), found);
    // a configured program is used as it is, whether one is beside the server or not
    assert_eq!(
        helper_program("/opt/helper/moqui-gpl-helper", GPL_HELPER, Some(&exe)),
        "/opt/helper/moqui-gpl-helper"
    );
    assert_eq!(helper_program(" other-helper ", GPL_HELPER, Some(&exe)), "other-helper");
    // another default name is looked for by its own name
    assert_eq!(helper_program("", "other-default", Some(&exe)), "other-default");
    std::fs::remove_dir_all(&dir).unwrap();
}
