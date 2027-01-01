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

use super::{grant_command, override_args};

/// Turning Developer tools off takes back each thing that turning them on allowed.
#[test]
fn all_that_is_allowed_is_taken_back() {
    let allow = override_args("org.moqui.desktop", true);
    let back = override_args("org.moqui.desktop", false);
    let undone: Vec<String> = allow
        .iter()
        .map(|arg| {
            arg.replace("--filesystem=", "--nofilesystem=")
                .replace("--talk-name=", "--no-talk-name=")
        })
        .collect();
    assert_eq!(back, undone);
    assert_ne!(allow, back);
}

/// The command is pasted into a shell as it is, and is for this user's own apps.
#[test]
fn the_command_reads_as_one_line_of_a_shell() {
    let command = grant_command();
    assert!(
        command.starts_with("flatpak override --user --filesystem=home "),
        "{command}"
    );
    assert!(
        command.ends_with(" --talk-name=org.freedesktop.Flatpak org.moqui.desktop"),
        "{command}"
    );
    assert!(
        command
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || " -=./".contains(ch)),
        "{command}"
    );
}
