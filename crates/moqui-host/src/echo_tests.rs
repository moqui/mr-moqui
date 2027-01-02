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

/// A pseudo-terminal: the end that types and reads what shows, the terminal, and its path.
fn terminal() -> (OwnedFd, OwnedFd, String) {
    let control = rustix::pty::openpt(rustix::pty::OpenptFlags::RDWR | rustix::pty::OpenptFlags::NOCTTY).unwrap();
    rustix::pty::grantpt(&control).unwrap();
    rustix::pty::unlockpt(&control).unwrap();
    let name = rustix::pty::ptsname(&control, Vec::new()).unwrap();
    let path = name.to_str().unwrap().to_string();
    let terminal = opened(&path);
    (control, terminal, path)
}

fn opened(path: &str) -> OwnedFd {
    use std::os::unix::fs::OpenOptionsExt as _;
    let noctty = i32::try_from(rustix::fs::OFlags::NOCTTY.bits()).unwrap();
    let options = std::fs::File::options()
        .read(true)
        .write(true)
        .custom_flags(noctty)
        .open(path);
    options.unwrap().into()
}

fn echoes(terminal: &OwnedFd) -> bool {
    tcgetattr(terminal).unwrap().local_modes.contains(LocalModes::ECHO)
}

/// A signal that ends the process while it reads a secret turns the echo on again, also where the process answers the
/// signal itself. Each in a process of its own.
#[test]
fn a_signal_while_a_secret_is_read_turns_the_echo_on() {
    const CHILD: &str = "MOQUI_TEST_ECHO_TERMINAL";
    if let Ok(path) = std::env::var(CHILD) {
        let _quiet = super::off(&opened(&path)).unwrap();
        std::thread::sleep(std::time::Duration::from_secs(20));
        return;
    }
    let until = |what: &str, done: &mut dyn FnMut() -> bool| {
        let begun = std::time::Instant::now();
        while !done() {
            assert!(begun.elapsed().as_secs() < 15, "{what}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
    };
    let this = "echo::tests::a_signal_while_a_secret_is_read_turns_the_echo_on";
    for (signal, status) in [
        (rustix::process::Signal::INT, 130),
        (rustix::process::Signal::TERM, 143),
        (rustix::process::Signal::QUIT, 131),
    ] {
        let (_control, terminal, path) = terminal();
        let mut child = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", this])
            .env(CHILD, &path)
            .stdout(std::process::Stdio::null())
            .spawn()
            .unwrap();
        until("the echo goes off", &mut || !echoes(&terminal));
        rustix::process::kill_process(rustix::process::Pid::from_child(&child), signal).unwrap();
        let ended = child.wait().unwrap();
        assert!(echoes(&terminal), "the echo is on after {signal:?}");
        assert_eq!(ended.code(), Some(status), "{signal:?}: {ended}");
    }
}

/// The wait after a wrong entry shows nothing typed in it, and the next question does not take it.
#[test]
fn what_is_typed_in_the_wait_after_a_wrong_entry_neither_shows_nor_answers() {
    let (control, terminal, _path) = terminal();
    std::thread::scope(|scope| {
        let waiting = scope.spawn(|| super::wait_quietly_at(&terminal, std::time::Duration::from_millis(400)));
        while echoes(&terminal) {
            assert!(!waiting.is_finished(), "the echo went off in the wait");
            std::thread::yield_now();
        }
        rustix::io::write(&control, b"a secret\n").unwrap();
    });
    assert!(echoes(&terminal), "on again after the wait");
    assert_eq!(rustix::io::ioctl_fionread(&control).unwrap(), 0, "nothing shows");
    assert_eq!(
        rustix::io::ioctl_fionread(&terminal).unwrap(),
        0,
        "nothing is left to read"
    );
}

/// A terminal's echo is off until the guard is dropped, then as it was; what has no echo to turn off is refused, so a
/// secret is never read with it on.
#[test]
fn the_echo_is_off_while_a_secret_is_read_or_it_is_refused() {
    let (_control, terminal, _path) = terminal();
    let echoes = || echoes(&terminal);
    assert!(echoes());
    let quiet = super::off(&terminal).unwrap();
    assert!(!echoes());
    drop(quiet);
    assert!(echoes());

    let file: OwnedFd = std::fs::File::open("/dev/null").unwrap().into();
    let refused = super::off(&file).unwrap_err().to_string();
    assert!(refused.contains("would show"), "{refused}");
}
