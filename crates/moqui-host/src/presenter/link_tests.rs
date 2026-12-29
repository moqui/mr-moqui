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

use std::ffi::OsStr;

use super::{child_command, told_port, CHILD_TOKEN_ENV};

#[test]
fn the_child_worker_opens_its_own_port_and_gets_the_token_with_a_named_environment() {
    let command = child_command(
        std::path::Path::new("/opt/moqui/moqui"),
        "t0ken",
        2,
        std::path::Path::new("/tmp/x"),
    );
    let args: Vec<&OsStr> = command.get_args().collect();
    assert_eq!(
        args[..3],
        [
            OsStr::new("browser-worker"),
            OsStr::new("--listen"),
            OsStr::new("127.0.0.1:0")
        ]
    );
    assert!(args.contains(&OsStr::new("--with-parent")));
    assert!(
        !args.iter().any(|arg| arg.to_string_lossy().contains("t0ken")),
        "{args:?}"
    );
    let env: Vec<String> = command
        .get_envs()
        .filter(|(_, value)| value.is_some())
        .map(|(name, _)| name.to_string_lossy().to_string())
        .collect();
    assert!(env.iter().any(|name| name == CHILD_TOKEN_ENV));
    // cargo sets these for a test: they are the server's own environment here, which the child does not get
    assert!(std::env::vars().any(|(name, _)| name.starts_with("CARGO")));
    assert!(!env.iter().any(|name| name.starts_with("CARGO")), "{env:?}");
}

#[test]
fn the_port_is_the_one_the_child_tells_first() {
    let told = |said: &str| told_port(&mut said.as_bytes());
    assert_eq!(told("browser worker port 49152\n"), Some(49152));
    assert_eq!(told(""), None, "it ended before it had one");
    assert_eq!(told("something else\nbrowser worker port 49152\n"), None);
    assert_eq!(told("browser worker port 99999\n"), None);
}
