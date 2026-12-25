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

use std::os::fd::OwnedFd;

use rustix::termios::{tcgetattr, LocalModes};

/// A terminal's echo is off until the guard is dropped, then as it was; what has no echo to turn off is refused, so a
/// secret is never read with it on.
#[test]
fn the_echo_is_off_while_a_secret_is_read_or_it_is_refused() {
    let control = rustix::pty::openpt(rustix::pty::OpenptFlags::RDWR | rustix::pty::OpenptFlags::NOCTTY).unwrap();
    rustix::pty::grantpt(&control).unwrap();
    rustix::pty::unlockpt(&control).unwrap();
    let name = rustix::pty::ptsname(&control, Vec::new()).unwrap();
    let terminal: OwnedFd = std::fs::File::options()
        .read(true)
        .write(true)
        .open(name.to_str().unwrap())
        .unwrap()
        .into();
    let echoes = || tcgetattr(&terminal).unwrap().local_modes.contains(LocalModes::ECHO);
    assert!(echoes());
    let quiet = super::off(&terminal).unwrap();
    assert!(!echoes());
    drop(quiet);
    assert!(echoes());

    let file: OwnedFd = std::fs::File::open("/dev/null").unwrap().into();
    let refused = super::off(&file).unwrap_err().to_string();
    assert!(refused.contains("would show"), "{refused}");
}
