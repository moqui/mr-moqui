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

use super::{parse, Info};

/// The package as it is installed: no program outside the sandbox.
#[test]
fn the_package_alone_starts_nothing_outside_its_sandbox() {
    let text = "[Application]\nname=org.moqui.desktop\nruntime=runtime/org.gnome.Platform/x86_64/51\n\n[Context]\n\
                shared=network;ipc;\ndevices=all;\n\n[Session Bus Policy]\norg.freedesktop.secrets=talk\n";
    let expected = Info {
        app_id: "org.moqui.desktop".to_string(),
        host_commands: false,
    };
    assert_eq!(parse(text), Some(expected));
}

/// The override of Developer tools; one that takes it away again (`none`), and the name on the other bus, do not count.
#[test]
fn an_override_allows_commands_outside_and_takes_them_back() {
    let with = |group: &str, policy: &str| {
        parse(&format!(
            "[Application]\nname=org.moqui.desktop\n[{group}]\norg.freedesktop.Flatpak={policy}\n"
        ))
        .unwrap()
        .host_commands
    };
    assert!(with("Session Bus Policy", "talk"));
    assert!(!with("Session Bus Policy", "none"));
    assert!(!with("Session Bus Policy", "see"));
    assert!(!with("System Bus Policy", "talk"));
}

#[test]
fn a_file_with_no_application_is_no_flatpak_app() {
    assert_eq!(parse("[Runtime]\nname=org.gnome.Platform\n"), None);
    assert_eq!(parse(""), None);
}
