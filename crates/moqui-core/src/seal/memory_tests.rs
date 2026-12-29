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

use std::sync::Arc;
use std::time::Duration;

use super::{after_seal, drain, drain_limit, AfterSeal, DRAIN_DEFAULT};

/// After a seal the process stays only when no work holds the server's state: work that ends within the limit lets it
/// stay sealed; work blocked past the limit ends the process (plans/archive/Sealed-Secrets.md §3.5, §4 S5).
#[test]
fn a_seal_with_work_blocked_past_the_limit_ends_the_process() {
    assert_eq!(after_seal(0), AfterSeal::StaySealed);
    assert_eq!(after_seal(2), AfterSeal::Exit(2));

    let state = Arc::new(());
    let weak = Arc::downgrade(&state);
    let held = Arc::clone(&state);
    drop(state);
    let ending = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(30));
        drop(held);
    });
    assert_eq!(
        drain(&weak, Duration::from_secs(5), Duration::from_millis(5)),
        AfterSeal::StaySealed
    );
    ending.join().unwrap();

    let state = Arc::new(());
    let weak = Arc::downgrade(&state);
    let blocked = Arc::clone(&state);
    drop(state);
    assert_eq!(
        drain(&weak, Duration::from_millis(40), Duration::from_millis(5)),
        AfterSeal::Exit(1)
    );
    drop(blocked);
}

/// `seal@drain-seconds` from the conf, its default when unset or not a number.
#[test]
fn the_drain_limit_is_a_conf_attribute_with_its_default() {
    let conf = |text: &str| moqui_lib::node::MNode::parse_text("conf", text).unwrap();
    assert_eq!(drain_limit(&conf("<moqui-conf/>"), &[]), DRAIN_DEFAULT);
    assert_eq!(
        drain_limit(&conf(r#"<moqui-conf><seal drain-seconds="7"/></moqui-conf>"#), &[]),
        Duration::from_secs(7)
    );
    assert_eq!(
        drain_limit(&conf(r#"<moqui-conf><seal drain-seconds="soon"/></moqui-conf>"#), &[]),
        DRAIN_DEFAULT
    );
    // one the server's own user set in runtime/.env is ignored: it could keep a sealed process running
    use crate::context::conf_env::{Outcome, Override, Source};
    let from_env = Override {
        name: "moqui_conf__seal__drain_seconds".to_string(),
        source: Source::DotEnv,
        selector: Some("seal@drain-seconds".to_string()),
        secret: false,
        outcome: Outcome::Set,
    };
    assert_eq!(
        drain_limit(
            &conf(r#"<moqui-conf><seal drain-seconds="99999"/></moqui-conf>"#),
            &[from_env]
        ),
        DRAIN_DEFAULT
    );
}

/// The root key's buffer and the crypt pass are cleared by their types (§3.5): the root key is a `Zeroizing` buffer,
/// cleared in place when dropped, and a crypt pass config clears its pass when it drops.
#[test]
fn the_root_key_buffer_and_the_crypt_pass_are_cleared() {
    let mut buffer = std::mem::ManuallyDrop::new(zeroize::Zeroizing::new([7_u8; 32]));
    // SAFETY: the buffer is inline in `buffer`, which stays allocated; only its drop is run, once.
    unsafe { std::mem::ManuallyDrop::drop(&mut buffer) };
    let bytes: &[u8; 32] = &buffer;
    assert_eq!(*bytes, [0_u8; 32]);

    let root = super::super::RootKey::from_slice(&[9_u8; 32]).unwrap();
    assert_eq!(root.expose(), &[9_u8; 32]);
    drop(root);

    let mut config = crate::entity::crypto::CryptConfig {
        pass: "the crypt pass".to_string(),
        salt: String::new(),
        iterations: 10,
        algorithm: String::new(),
    };
    zeroize::Zeroize::zeroize(&mut config.pass);
    assert!(config.pass.is_empty());
}

/// A command that asked for it makes no core dump from the seal it comes to on, and is as it was before that.
#[cfg(unix)]
#[test]
fn a_command_is_hardened_as_it_comes_to_a_seal() {
    const CHILD: &str = "MOQUI_TEST_AT_OPEN";
    if std::env::var_os(CHILD).is_some() {
        let core = || rustix::process::getrlimit(rustix::process::Resource::Core).current;
        super::before_seal(false);
        println!("before {:?}", core());
        super::harden_at_open();
        println!("asked {:?}", core());
        super::before_seal(false);
        println!("at the seal {:?}", core());
        return;
    }
    // a core limit of its own, above none, whatever this process has
    let mut shell = std::process::Command::new("/bin/sh");
    shell
        .args(["-c", "ulimit -S -c \"$(ulimit -H -c)\"; exec \"$0\" \"$@\""])
        .arg(std::env::current_exe().unwrap())
        .args([
            "--exact",
            "seal::memory::tests::a_command_is_hardened_as_it_comes_to_a_seal",
            "--nocapture",
        ])
        .env(CHILD, "1");
    let said = String::from_utf8(shell.output().unwrap().stdout).unwrap();
    assert!(said.contains("at the seal Some(0)"), "{said}");
    // a host that allows no core dump at all has none to turn off
    let line = |name: &str| {
        said.lines()
            .find_map(|line| line.split_once(name))
            .map(|(_, value)| value.to_string())
    };
    assert_eq!(line("before "), line("asked "), "{said}");
}

/// A server shuts its memory and its open files to its user's other processes, but for one in an agent's run, whose files are
/// measured, and which is no production server. Asked of processes of their own, since it is the process that changes.
#[cfg(target_os = "linux")]
#[test]
fn only_a_server_in_an_agents_run_stays_readable() {
    const CHILD: &str = "MOQUI_TEST_HARDENED";
    if std::env::var_os(CHILD).is_some() {
        super::harden_process();
        println!("is {:?}", rustix::process::dumpable_behavior().unwrap());
        for purpose in ["dev", "production"] {
            super::close_production(crate::seal::SealConf::with_purpose(purpose).production());
            println!("{purpose} {:?}", rustix::process::dumpable_behavior().unwrap());
        }
        return;
    }
    let hardened = |agents: bool| {
        let mut child = std::process::Command::new(std::env::current_exe().unwrap());
        let this = "seal::memory::tests::only_a_server_in_an_agents_run_stays_readable";
        child.args(["--exact", this, "--nocapture"]).env(CHILD, "1");
        child.env_remove(super::AGENT_RUN);
        if agents {
            child.env(super::AGENT_RUN, "1");
        }
        String::from_utf8(child.output().unwrap().stdout).unwrap()
    };
    let (server, agents) = (hardened(false), hardened(true));
    assert!(server.contains("is NotDumpable"), "{server}");
    assert!(
        agents.contains("is Dumpable") && agents.contains("dev Dumpable"),
        "{agents}"
    );
    assert!(agents.contains("production NotDumpable"), "{agents}");
}
