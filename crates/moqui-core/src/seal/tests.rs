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

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Arc;

use super::*;

/// A directory of its own for one test's seal, removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-seal-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn seal_path(&self) -> PathBuf {
        file::path_in(&self.0)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn keeper(scratch: &Scratch, purpose: &str) -> Keeper {
    Keeper::open(&scratch.seal_path(), SealConf::with_purpose(purpose)).unwrap()
}

fn conf_with(purpose: &str, method: &str) -> SealConf {
    SealConf {
        method: method.to_string(),
        ..SealConf::with_purpose(purpose)
    }
}

#[test]
fn a_first_start_on_a_dev_instance_makes_the_dev_seal_and_the_next_start_opens_it() {
    let scratch = Scratch::new();
    let first = keeper(&scratch, "dev");
    assert_eq!(first.start(Mode::Operator).unwrap(), Start::Unsealed);
    let status = first.status();
    assert_eq!(
        (status.state, status.method.as_str(), status.generation),
        (State::Unsealed, "dev", 1)
    );
    assert!(!status.ephemeral);
    let written = file::load(&scratch.seal_path()).unwrap().expect("seal.json written");
    assert_eq!(written.root_id, status.root_id);
    // a restart: the same seal opens, with the same root key
    let second = keeper(&scratch, "test");
    assert_eq!(second.start(Mode::Unattended).unwrap(), Start::Unsealed);
    assert_eq!(second.status().root_id, status.root_id);
}

#[test]
fn a_production_first_start_waits_for_init_and_an_unattended_boot_makes_no_seal() {
    let scratch = Scratch::new();
    let server = keeper(&scratch, "production");
    assert!(
        matches!(server.start(Mode::Operator).unwrap(), Start::Waiting(reason) if reason.contains("operator init"))
    );
    assert!(!server.is_unsealed());
    let tool = keeper(&scratch, "production");
    assert_eq!(tool.start(Mode::Unattended).unwrap(), Start::Unsealed);
    assert!(tool.status().ephemeral);
    assert!(
        !scratch.seal_path().exists(),
        "an unattended production boot writes no seal"
    );
}

#[test]
fn the_dev_seal_is_refused_on_a_production_instance() {
    let scratch = Scratch::new();
    let refused = keeper(&scratch, "production")
        .init(Init {
            method: MethodKind::Dev,
            passphrase: None,
        })
        .unwrap_err();
    assert!(
        refused.to_string().contains("refused on a production instance"),
        "{refused}"
    );
    // a dev seal made on a dev instance does not open once the purpose is production: a server waits for the rekey
    // off it, an unattended boot is refused naming it
    keeper(&scratch, "dev").start(Mode::Operator).unwrap();
    let production = keeper(&scratch, "production");
    match production.start(Mode::Operator).unwrap() {
        Start::Waiting(reason) => assert!(reason.contains("rekey --method"), "{reason}"),
        Start::Unsealed => panic!("a production server opened the dev seal"),
    }
    assert!(production.status().reason.contains("dev seal on a production instance"));
    let err = keeper(&scratch, "production").start(Mode::Unattended).unwrap_err();
    assert!(
        err.to_string().contains("refused on a production instance") && err.to_string().contains("rekey"),
        "{err}"
    );
    assert!(production.unseal(UnsealInput::Automatic).is_err());
    assert!(!production.is_unsealed());
}

/// Off the dev seal on a production instance: the rekey makes a new root key, the method's wrap and the recovery
/// shares; the bootstrap secrets, the `SecretValue` data key and the keyring's key are moved onto the new root, the old
/// dev key opens nothing after, and a restart opens the new seal by its passphrase.
#[test]
fn a_rekey_off_the_dev_seal_makes_a_production_seal_with_a_new_root() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let dev = keeper(&scratch, "dev");
    dev.start(Mode::Operator).unwrap();
    dev.set_bootstrap_secret("transactional-password", b"pg-secret")
        .unwrap();
    let data_key = dev.secret_value_key().unwrap().write;
    let keyring_key = dev.keyring().unwrap().key.write;
    let dev_root = dev.status().root_id;
    let dev_file = dev.seal_file().unwrap();
    drop(dev);

    let production = keeper(&scratch, "production");
    assert!(matches!(production.start(Mode::Operator).unwrap(), Start::Waiting(_)));
    let to_dev = production
        .rekey(rotate::Rekey {
            auth: rotate::RekeyAuth::Dev,
            method: MethodKind::Dev,
            passphrase: None,
        })
        .unwrap_err();
    assert!(
        to_dev.to_string().contains("refused on a production instance"),
        "{to_dev}"
    );
    drop(production);
    // the rekey itself under the test purpose: a production one wraps at the server's Argon2 cost, too slow for a test
    let production = keeper(&scratch, "test");
    let issued = production
        .rekey(rotate::Rekey {
            auth: rotate::RekeyAuth::Dev,
            method: MethodKind::Passphrase,
            passphrase: Some(Zeroizing::new(MAC_PASSPHRASE.to_string())),
        })
        .unwrap();
    assert_eq!(issued.recovery_shares.len(), 5);
    assert!(production.is_unsealed());
    let status = production.status();
    assert_ne!(status.root_id, dev_root);
    assert_eq!((status.method.as_str(), status.generation), ("passphrase", 2));
    assert_eq!(
        production
            .bootstrap_secret("transactional-password")
            .unwrap()
            .unwrap()
            .as_slice(),
        b"pg-secret"
    );
    assert_eq!(
        production.secret_value_key().unwrap().write.as_bytes(),
        data_key.as_bytes()
    );
    assert_eq!(
        production.keyring().unwrap().key.write.as_bytes(),
        keyring_key.as_bytes()
    );
    // new ones are there for the rows, which stay under these until the server has moved them (settle_tests.rs)
    assert!(production.is_settling());
    // a second rekey by the dev authorization is refused: the seal is a passphrase seal now
    assert!(production
        .rekey(rotate::Rekey {
            auth: rotate::RekeyAuth::Dev,
            method: MethodKind::Passphrase,
            passphrase: Some(Zeroizing::new(MAC_PASSPHRASE.to_string())),
        })
        .is_err());
    drop(production);

    // the old dev key no longer names this seal's root
    let file = file::load(&scratch.seal_path()).unwrap().unwrap();
    let old_root = methods::automatic(MethodKind::Dev)
        .unwrap()
        .unwrap(&dev_file.method, &SealConf::with_purpose("dev"))
        .unwrap();
    assert!(check_root(&file, &old_root, OpenedBy::Method).is_err());
    let restarted = keeper(&scratch, "test");
    assert!(matches!(restarted.start(Mode::Operator).unwrap(), Start::Waiting(_)));
    restarted
        .unseal(UnsealInput::Passphrase(Zeroizing::new(MAC_PASSPHRASE.to_string())))
        .unwrap();
    assert!(restarted.is_unsealed());
    let recovered = keeper(&scratch, "test");
    enter_recovery(&recovered, &issued.recovery_shares[..3]).unwrap();
    assert!(recovered.is_unsealed());
}

/// `init` over the dev seal is the rekey off it (a new root key, the recovery shares), not "a seal already": what an
/// operator runs first on a runtime that came with a dev seal. A second init over the seal it made is refused.
#[test]
fn init_over_the_dev_seal_makes_the_production_seal() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let dev = keeper(&scratch, "dev");
    dev.start(Mode::Operator).unwrap();
    let dev_root = dev.status().root_id;
    drop(dev);
    // under the test purpose: a production passphrase seal wraps at the server's Argon2 cost, too slow for a test
    let operator = keeper(&scratch, "test");
    let issued = operator
        .init(Init {
            method: MethodKind::Passphrase,
            passphrase: Some(Zeroizing::new(MAC_PASSPHRASE.to_string())),
        })
        .unwrap();
    assert_eq!(issued.recovery_shares.len(), 5);
    let status = operator.status();
    assert_eq!((status.method.as_str(), status.generation), ("passphrase", 2));
    assert_ne!(status.root_id, dev_root);
    let again = operator
        .init(Init {
            method: MethodKind::Passphrase,
            passphrase: Some(Zeroizing::new(MAC_PASSPHRASE.to_string())),
        })
        .unwrap_err();
    assert!(
        again.to_string().contains("has a seal already") && again.to_string().contains("passphrase"),
        "{again}"
    );
}

/// A rekey authorized by the current passphrase: a wrong one is refused and counted, the right one rewraps the same
/// root key under the new passphrase, which opens it after; the old one no longer does.
#[test]
fn a_rekey_by_the_current_passphrase_sets_a_new_one() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let keeper = keeper(&scratch, "test");
    keeper.set_base_delay(Duration::from_millis(1));
    init(&keeper, MethodKind::Passphrase, Some(MAC_PASSPHRASE));
    let root = keeper.status().root_id;
    let rekey = |current: &str| {
        keeper.rekey(rotate::Rekey {
            auth: rotate::RekeyAuth::Passphrase(Zeroizing::new(current.to_string())),
            method: MethodKind::Passphrase,
            passphrase: Some(Zeroizing::new("a new passphrase, long enough".to_string())),
        })
    };
    let wrong = rekey("not the passphrase at all").unwrap_err();
    assert!(wrong.to_string().contains("wrong passphrase"), "{wrong}");
    assert_eq!(keeper.status().failures, 1);
    std::thread::sleep(Duration::from_millis(5));
    rekey(MAC_PASSPHRASE).unwrap();
    assert_eq!(keeper.status().root_id, root);
    let next = reopen(&scratch, "test");
    next.set_base_delay(Duration::from_millis(1));
    assert!(next
        .unseal(UnsealInput::Passphrase(Zeroizing::new(MAC_PASSPHRASE.to_string())))
        .is_err());
    std::thread::sleep(Duration::from_millis(5));
    next.unseal(UnsealInput::Passphrase(Zeroizing::new(
        "a new passphrase, long enough".to_string(),
    )))
    .unwrap();
    assert!(next.is_unsealed());
}

#[test]
fn the_method_recorded_at_init_wins_over_the_conf() {
    let scratch = Scratch::new();
    keeper(&scratch, "dev").start(Mode::Operator).unwrap();
    // a conf that names another method neither moves the seal nor stops it opening
    let other = Keeper::open(&scratch.seal_path(), conf_with("dev", "passphrase")).unwrap();
    assert_eq!(other.start(Mode::Operator).unwrap(), Start::Unsealed);
    assert_eq!(other.status().method, "dev");
    assert_eq!(file::load(&scratch.seal_path()).unwrap().unwrap().method_kind(), "dev");
    // and init does not make a second seal over the first
    assert!(other
        .init(Init {
            method: MethodKind::Dev,
            passphrase: None,
        })
        .unwrap_err()
        .to_string()
        .contains("has a seal already"));
}

#[test]
fn seal_drops_the_key_tells_the_watchers_and_waits_for_unseal() {
    let scratch = Scratch::new();
    let keeper = Arc::new(keeper(&scratch, "dev"));
    keeper.start(Mode::Operator).unwrap();
    let told = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&told);
    let watch = keeper.on_seal(Arc::new(move || flag.store(true, Ordering::SeqCst)));
    keeper.seal();
    assert!(told.load(Ordering::SeqCst));
    assert!(!keeper.is_unsealed());
    assert_eq!(keeper.status().state, State::Sealed);
    // an automatic method does not open again at the next start once an operator sealed it
    assert!(matches!(keeper.start(Mode::Operator).unwrap(), Start::Waiting(_)));
    assert_eq!(keeper.unseal(UnsealInput::Automatic).unwrap().state, State::Unsealed);
    drop(watch);
    told.store(false, Ordering::SeqCst);
    keeper.seal();
    assert!(!told.load(Ordering::SeqCst), "a dropped watch is not told");
}

#[test]
fn a_wait_ends_on_unseal_or_when_abandoned() {
    let scratch = Scratch::new();
    let keeper = Arc::new(keeper(&scratch, "dev"));
    keeper.start(Mode::Operator).unwrap();
    keeper.seal();
    let waiter = Arc::clone(&keeper);
    let waiting = std::thread::spawn(move || waiter.wait_unsealed());
    keeper.unseal(UnsealInput::Automatic).unwrap();
    waiting.join().unwrap().unwrap();
    keeper.seal();
    let waiter = Arc::clone(&keeper);
    let waiting = std::thread::spawn(move || waiter.wait_unsealed());
    std::thread::sleep(Duration::from_millis(20));
    keeper.abandon();
    assert!(waiting.join().unwrap().is_err());
}

#[test]
fn two_processes_making_a_seal_at_once_end_with_one() {
    let scratch = Scratch::new();
    let first = keeper(&scratch, "dev");
    let second = keeper(&scratch, "dev");
    first.start(Mode::Operator).unwrap();
    // the second keeper loaded no file when it was made, and opens the first one's instead of replacing it
    assert_eq!(second.start(Mode::Operator).unwrap(), Start::Unsealed);
    assert_eq!(first.status().root_id, second.status().root_id);
}

#[test]
fn the_seal_file_round_trips_and_refuses_what_it_does_not_read() {
    let scratch = Scratch::new();
    keeper(&scratch, "dev").start(Mode::Operator).unwrap();
    let text = std::fs::read_to_string(scratch.seal_path()).unwrap();
    let parsed = SealFile::parse(&text).unwrap();
    assert_eq!(parsed.format, file::FORMAT);
    assert_eq!(parsed.version, file::VERSION);
    assert!(
        !format!("{parsed:?}").contains(parsed.method_text("key").unwrap()),
        "Debug hides the dev key"
    );
    let newer = text.replace("\"version\": 1", "\"version\": 99");
    assert!(SealFile::parse(&newer).unwrap_err().to_string().contains("newer"));
    assert!(SealFile::parse("{\"format\": \"other\"}").is_err());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(scratch.seal_path()).unwrap().permissions().mode();
        assert_eq!(mode & 0o077, 0, "seal.json is readable by its owner only");
    }
}

#[test]
fn a_write_stopped_before_its_rename_leaves_the_old_file() {
    let scratch = Scratch::new();
    keeper(&scratch, "dev").start(Mode::Operator).unwrap();
    let before = std::fs::read_to_string(scratch.seal_path()).unwrap();
    let mut changed = SealFile::parse(&before).unwrap();
    changed.generation = 7;
    // a crash: the staged file is left on disk and never renamed
    std::mem::forget(file::stage_as_is(&scratch.seal_path(), &changed).unwrap());
    assert_eq!(std::fs::read_to_string(scratch.seal_path()).unwrap(), before);
    // a temporary file this new may be another process's write in progress: it stays
    let temps = || {
        std::fs::read_dir(scratch.seal_path().parent().unwrap())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.to_string_lossy().contains(".tmp-"))
            .collect::<Vec<_>>()
    };
    keeper(&scratch, "dev");
    assert_eq!(temps().len(), 1);
    let old = std::time::SystemTime::now() - Duration::from_secs(120);
    std::fs::File::options()
        .write(true)
        .open(&temps()[0])
        .unwrap()
        .set_modified(old)
        .unwrap();
    // the next keeper removes the old leftover and opens the old seal
    let next = keeper(&scratch, "dev");
    assert_eq!(next.start(Mode::Operator).unwrap(), Start::Unsealed);
    assert_eq!(next.status().generation, 1);
    let leftovers = std::fs::read_dir(scratch.seal_path().parent().unwrap())
        .unwrap()
        .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().contains(".tmp-"))
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn kms_and_transit_are_automatic_methods_and_an_unknown_method_is_refused() {
    // S11: both are built in (methods/cloud_tests.rs unseals by each against a stub)
    for kind in [MethodKind::Kms, MethodKind::Transit] {
        assert!(kind.automatic());
        assert_eq!(methods::automatic(kind).unwrap().kind(), kind);
    }
    assert!(MethodKind::parse("rot13").is_err());
    let conf =
        moqui_lib::node::MNode::parse_text("conf", r#"<moqui-conf><seal method="rot13"/></moqui-conf>"#).unwrap();
    assert!(SealConf::from_conf(&conf).is_err());
    let conf =
        moqui_lib::node::MNode::parse_text("conf", r#"<moqui-conf><seal shares="2" threshold="3"/></moqui-conf>"#)
            .unwrap();
    assert!(SealConf::from_conf(&conf).is_err());
}

#[test]
fn the_root_key_hides_itself() {
    let root = RootKey::random().unwrap();
    assert_eq!(format!("{root:?}"), "RootKey(..)");
    assert_eq!(root.id().len(), 32);
    assert_ne!(root.id(), RootKey::random().unwrap().id());
}

/// Passphrase seals at the vault crate's floor in these tests, which a production instance refuses.
fn cheap_passphrases() {
    methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
}

fn texts(shares: &[Zeroizing<String>]) -> Vec<Zeroizing<String>> {
    shares.iter().map(|share| Zeroizing::new(share.to_string())).collect()
}

fn init(keeper: &Keeper, method: MethodKind, passphrase: Option<&str>) -> Issued {
    keeper
        .init(Init {
            method,
            passphrase: passphrase.map(|text| Zeroizing::new(text.to_string())),
        })
        .unwrap()
}

/// A share of the right form that is not one of the seal's: a share of another split.
fn foreign_share() -> Zeroizing<String> {
    let other = Scratch::new();
    let keeper = keeper(&other, "test");
    init(&keeper, MethodKind::Shamir, None).method_shares.swap_remove(0)
}

#[test]
fn a_passphrase_seal_opens_with_its_passphrase_and_a_wrong_one_doubles_the_wait() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let made = keeper(&scratch, "test");
    let issued = init(&made, MethodKind::Passphrase, Some("correct horse battery"));
    assert_eq!(issued.recovery_shares.len(), 5);
    assert!(issued.method_shares.is_empty());
    let root_id = made.status().root_id;
    let keeper = keeper(&scratch, "test");
    keeper.set_base_delay(Duration::from_millis(40));
    assert!(matches!(keeper.start(Mode::Operator).unwrap(), Start::Waiting(_)));
    let wrong = |keeper: &Keeper| keeper.unseal(UnsealInput::Passphrase(Zeroizing::new("wrong horse".into())));
    assert!(wrong(&keeper).unwrap_err().to_string().contains("wrong passphrase"));
    let first = keeper.status();
    assert_eq!(first.failures, 1);
    assert!(first.retry_after_ms > 0 && first.retry_after_ms <= 40);
    // the next attempt before the wait is over is not taken, and not counted
    assert!(wrong(&keeper).unwrap_err().to_string().contains("wait"));
    assert_eq!(keeper.status().failures, 1);
    std::thread::sleep(Duration::from_millis(50));
    assert!(wrong(&keeper).is_err());
    let second = keeper.status();
    assert_eq!(second.failures, 2);
    assert!(
        second.retry_after_ms > 40,
        "the wait doubles: {}",
        second.retry_after_ms
    );
    std::thread::sleep(Duration::from_millis(90));
    let opened = keeper
        .unseal(UnsealInput::Passphrase(Zeroizing::new("correct horse battery".into())))
        .unwrap();
    assert_eq!((opened.state, opened.failures), (State::Unsealed, 0));
    assert_eq!(opened.root_id, root_id);
}

#[test]
fn the_wait_after_wrong_entries_stops_at_the_most_set() {
    cheap_passphrases();
    let scratch = Scratch::new();
    init(
        &keeper(&scratch, "test"),
        MethodKind::Passphrase,
        Some("correct horse battery"),
    );
    let keeper = Keeper::open(
        &scratch.seal_path(),
        SealConf {
            unseal_max_delay: Duration::from_millis(30),
            ..SealConf::with_purpose("test")
        },
    )
    .unwrap();
    keeper.set_base_delay(Duration::from_millis(20));
    for _ in 0..3 {
        let _ = keeper.unseal(UnsealInput::Passphrase(Zeroizing::new("wrong horse".into())));
        assert!(keeper.status().retry_after_ms <= 30);
        std::thread::sleep(Duration::from_millis(35));
    }
}

#[test]
fn a_production_instance_refuses_a_passphrase_seal_under_the_server_cost() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let err = keeper(&scratch, "production")
        .init(Init {
            method: MethodKind::Passphrase,
            passphrase: Some(Zeroizing::new("correct horse battery".into())),
        })
        .unwrap_err();
    assert!(err.to_string().contains("256 MiB"), "{err}");
    // a cheap seal made elsewhere does not open on a production instance either
    init(
        &keeper(&scratch, "test"),
        MethodKind::Passphrase,
        Some("correct horse battery"),
    );
    let production = keeper(&scratch, "production");
    let err = production
        .unseal(UnsealInput::Passphrase(Zeroizing::new("correct horse battery".into())))
        .unwrap_err();
    assert!(err.to_string().contains("256 MiB"), "{err}");
}

#[test]
fn a_shamir_seal_opens_with_its_threshold_of_shares_and_refuses_a_wrong_one_on_entry() {
    let scratch = Scratch::new();
    let issued = init(&keeper(&scratch, "production"), MethodKind::Shamir, None);
    assert_eq!((issued.method_shares.len(), issued.recovery_shares.len()), (5, 5));
    let keeper = keeper(&scratch, "production");
    keeper.set_base_delay(Duration::from_millis(10));
    let share = |text: &Zeroizing<String>| UnsealInput::Share(Zeroizing::new(text.to_string()));
    assert_eq!(
        keeper.unseal(share(&issued.method_shares[4])).unwrap().state,
        State::Unsealing
    );
    // a share of another split is refused at once and counted; the one entered stays
    assert!(keeper
        .unseal(share(&foreign_share()))
        .unwrap_err()
        .to_string()
        .contains("wrong share"));
    assert!(keeper
        .unseal(UnsealInput::Share(Zeroizing::new("not a share".into())))
        .is_err());
    std::thread::sleep(Duration::from_millis(30));
    // the same share twice is refused, not counted
    let failures = keeper.status().failures;
    assert!(keeper
        .unseal(share(&issued.method_shares[4]))
        .unwrap_err()
        .to_string()
        .contains("already"));
    assert_eq!(keeper.status().failures, failures);
    let status = keeper.unseal(share(&issued.method_shares[1])).unwrap();
    assert_eq!((status.state, status.entered, status.needed), (State::Unsealing, 2, 3));
    // a recovery share is not one of the method's
    assert!(keeper.unseal(share(&issued.recovery_shares[0])).is_err());
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(
        keeper.unseal(share(&issued.method_shares[0])).unwrap().state,
        State::Unsealed
    );
}

#[test]
fn the_recovery_shares_open_any_method_and_rekey_changes_only_the_method() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let made = keeper(&scratch, "test");
    let issued = init(&made, MethodKind::Passphrase, Some("correct horse battery"));
    made.set_bootstrap_secret("transactional-password", b"pg-secret")
        .unwrap();
    let data_key = made.secret_value_key().unwrap().write;
    let keyring_key = made.keyring().unwrap().key.write;
    let root_id = made.status().root_id;
    // a lost passphrase: three recovery shares open the seal
    let keeper = keeper(&scratch, "test");
    for share in &issued.recovery_shares[1..4] {
        keeper
            .unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert!(keeper.is_unsealed());
    assert_eq!(keeper.status().root_id, root_id);
    // rekey to shamir: new method shares, the same root key, recovery shares and bootstrap secrets
    let before = keeper.seal_file().unwrap();
    let rekeyed = keeper
        .rekey(rotate::Rekey {
            auth: rotate::RekeyAuth::RecoveryShares(texts(&issued.recovery_shares[..3])),
            method: MethodKind::Shamir,
            passphrase: None,
        })
        .unwrap();
    assert_eq!(rekeyed.method_shares.len(), 5);
    assert!(rekeyed.recovery_shares.is_empty());
    let after = keeper.seal_file().unwrap();
    assert_eq!(
        (after.method_kind(), after.generation, after.root_id.as_str()),
        ("shamir", 2, root_id.as_str())
    );
    assert_eq!(
        after.recovery.as_ref().unwrap().share_hashes,
        before.recovery.as_ref().unwrap().share_hashes
    );
    let reopened = reopen(&scratch, "test");
    for share in &rekeyed.method_shares[..3] {
        reopened
            .unseal(UnsealInput::Share(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert_eq!(
        reopened
            .bootstrap_secret("transactional-password")
            .unwrap()
            .unwrap()
            .as_slice(),
        b"pg-secret"
    );
    assert_eq!(reopened.secret_value_key().unwrap().write, data_key);
    // the keyring key too, so the keyring rows in the database still open (S1)
    assert_eq!(reopened.keyring().unwrap().key.write, keyring_key);
    // too few or wrong recovery shares do not rekey
    assert!(reopened
        .rekey(rotate::Rekey {
            auth: rotate::RekeyAuth::RecoveryShares(texts(&issued.recovery_shares[..2])),
            method: MethodKind::Shamir,
            passphrase: None
        })
        .is_err());
    let mut wrong = texts(&issued.recovery_shares[..2]);
    wrong.push(foreign_share());
    assert!(reopened
        .rekey(rotate::Rekey {
            auth: rotate::RekeyAuth::RecoveryShares(wrong),
            method: MethodKind::Shamir,
            passphrase: None
        })
        .unwrap_err()
        .to_string()
        .contains("wrong recovery share"));
}

#[test]
fn rotate_root_rewraps_everything_and_one_stopped_before_its_rename_keeps_the_old_root() {
    let scratch = Scratch::new();
    let keeper = Arc::new(keeper(&scratch, "production"));
    let issued = init(&keeper, MethodKind::Shamir, None);
    keeper.set_bootstrap_secret("crypt-pass", b"field-key-pass").unwrap();
    let data_key = keeper.secret_value_key().unwrap().write;
    let keyring_key = keeper.keyring().unwrap().key.write;
    let old_root = keeper.status().root_id;
    let old_text = std::fs::read_to_string(scratch.seal_path()).unwrap();

    // stopped before the rename: the new file was staged and never put in place
    {
        let mut inner = lock(&keeper.inner);
        let (mut seal, root, _) = keeper
            .rotated(
                &mut inner,
                &rotate::RotateRoot {
                    shares: texts(&issued.recovery_shares[..3]),
                    passphrase: None,
                },
            )
            .unwrap();
        assert_ne!(seal.root_id, old_root);
        std::mem::forget(file::stage(&scratch.seal_path(), &mut seal, &root).unwrap());
    }
    assert_eq!(std::fs::read_to_string(scratch.seal_path()).unwrap(), old_text);
    let after_crash = reopen(&scratch, "production");
    for share in &issued.method_shares[..3] {
        after_crash
            .unseal(UnsealInput::Share(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert_eq!(after_crash.status().root_id, old_root);
    assert_eq!(
        after_crash.bootstrap_secret("crypt-pass").unwrap().unwrap().as_slice(),
        b"field-key-pass"
    );

    after_crash
        .record_secret_generations(&[("ops-token".to_string(), 3)])
        .unwrap();
    // a rotation that completes: a new root key, new method shares, the same recovery shares and secrets
    let rotated = after_crash
        .rotate_root(rotate::RotateRoot {
            shares: texts(&issued.recovery_shares[2..5]),
            passphrase: None,
        })
        .unwrap();
    assert_eq!(rotated.method_shares.len(), 5);
    let new_root = after_crash.status().root_id;
    assert_ne!(new_root, old_root);
    let next = reopen(&scratch, "production");
    for share in &issued.recovery_shares[..3] {
        next.unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert_eq!(next.status().root_id, new_root);
    // and what it names of the stored secrets
    assert_eq!(next.seal_file().unwrap().secret_generations["ops-token"], 3);
    assert_eq!(
        next.bootstrap_secret("crypt-pass").unwrap().unwrap().as_slice(),
        b"field-key-pass"
    );
    // the keys the database's rows are under stay until the server has moved them to the new ones (settle_tests.rs)
    assert_eq!(next.secret_value_key().unwrap().write, data_key);
    assert_eq!(next.keyring().unwrap().key.write, keyring_key);
    assert!(next.is_settling());
    // the old method shares no longer open it
    let old_shares = reopen(&scratch, "production");
    old_shares.set_base_delay(Duration::from_millis(1));
    assert!(old_shares
        .unseal(UnsealInput::Share(Zeroizing::new(issued.method_shares[0].to_string())))
        .is_err());
}

#[test]
fn a_bootstrap_secret_moved_to_another_name_does_not_open() {
    let scratch = Scratch::new();
    let keeper = keeper(&scratch, "test");
    keeper.start(Mode::Operator).unwrap();
    keeper.set_bootstrap_secret("a", b"first").unwrap();
    keeper.set_bootstrap_secret("b", b"second").unwrap();
    keeper.set_bootstrap_secret("b", b"second again").unwrap();
    let mut seal = file::load(&scratch.seal_path()).unwrap().unwrap();
    assert_eq!(seal.bootstrap["b"].generation, 2);
    let moved = seal.bootstrap["a"].clone();
    seal.bootstrap.insert("b".to_string(), moved);
    // written as the keeper writes, its MAC set: the value's own binding to its name refuses it
    keeper.write(&lock(&keeper.inner), &mut seal).unwrap();
    let reopened = reopen(&scratch, "test");
    reopened.start(Mode::Operator).unwrap();
    assert_eq!(reopened.bootstrap_secret("a").unwrap().unwrap().as_slice(), b"first");
    assert!(reopened.bootstrap_secret("b").is_err());
    assert!(reopened.bootstrap_secret("none").unwrap().is_none());
    keeper.seal();
    assert!(keeper.bootstrap_secret("a").is_err(), "sealed: no bootstrap secret");
}

/// A stub of `systemd-creds` in `dir`: the headers of a credential bound to the TPM2 and PCR 7 (72 bytes), then its
/// input, in base64, for encrypt, and that input for decrypt; it fails while `fail` is in `dir`, and the arguments of
/// each call are a line of `calls` there.
#[cfg(unix)]
fn stub_systemd_creds(dir: &std::path::Path) -> String {
    let path = dir.join("systemd-creds");
    std::fs::write(
        &path,
        format!(
            "#!/bin/sh\necho \"$*\" >> '{0}/calls'\n[ -e '{0}/fail' ] && {{ echo 'no TPM' >&2; exit 1; }}\ncase \"$1\" in\n  encrypt) echo DHzAexF2RZGcSwvqCLwg/iAAAAABAAAADAAAABAAAAABAQEBAQEBAQEBAQEAAAAAgAAAAAAAAAALACMAAgAAAAIAAAACAgIC; base64 ;;\n  decrypt) base64 -d | tail -c +73 ;;\n  *) exit 2 ;;\nesac\n",
            dir.display()
        ),
    )
    .unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    path.display().to_string()
}

/// A program that refuses before it reads its input is reported by its own words, not as a pipe that broke while the
/// input was written: in a busy run the TPM stub's "no TPM" had been lost so.
#[cfg(unix)]
#[test]
fn a_program_that_refuses_before_reading_its_input_says_why() {
    let scratch = Scratch::new();
    let command = stub_systemd_creds(&scratch.0);
    std::fs::write(scratch.0.join("fail"), "").unwrap();
    // more than a pipe holds, so the write is still going when the program has ended
    let input = vec![b'x'; 1 << 20];
    let error = super::methods::tpm::run(&command, &["decrypt"], &input)
        .unwrap_err()
        .to_string();
    assert!(error.contains("no TPM"), "{error}");
}

/// A program that ends with success without reading its input answered nothing of it: an error, never its empty output
/// taken for the answer.
#[cfg(unix)]
#[test]
fn a_program_that_succeeds_without_reading_its_input_is_an_error() {
    let scratch = Scratch::new();
    let path = scratch.0.join("systemd-creds");
    std::fs::write(&path, "#!/bin/sh\nexit 0\n").unwrap();
    use std::os::unix::fs::PermissionsExt as _;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
    // more than a pipe holds, so the write is still going when the program has ended
    let input = vec![b'x'; 1 << 20];
    let command = path.display().to_string();
    let error = super::methods::tpm::run(&command, &["decrypt"], &input)
        .unwrap_err()
        .to_string();
    assert!(error.contains("ended before reading its input"), "{error}");
}

/// The program gets the environment any child gets, and not the rest of the server's.
#[cfg(unix)]
#[test]
fn a_seal_program_gets_only_the_environment_a_child_needs() {
    let environment = super::methods::tpm::run("/usr/bin/env", &[], b"").unwrap();
    let environment = String::from_utf8(environment.to_vec()).unwrap();
    let names: Vec<&str> = environment
        .lines()
        .filter_map(|line| line.split_once('=').map(|(name, _)| name))
        .collect();
    assert!(names.contains(&"PATH"), "{names:?}");
    // cargo gives each test this one
    assert!(std::env::var_os("CARGO_MANIFEST_DIR").is_some() && !names.contains(&"CARGO_MANIFEST_DIR"));
}

#[cfg(unix)]
#[test]
fn a_tpm_first_start_holds_the_shares_once_and_a_failed_unseal_waits_for_the_recovery_shares() {
    let scratch = Scratch::new();
    let command = stub_systemd_creds(&scratch.0);
    let conf = SealConf {
        method: "tpm".to_string(),
        systemd_creds_command: command.clone(),
        ..SealConf::with_purpose("production")
    };
    let replaced = Scratch::new();
    let other = Keeper::open(&replaced.seal_path(), conf.clone()).unwrap();
    assert_eq!(other.start(Mode::Operator).unwrap(), Start::Unsealed);
    let (prepared, _) = other.prepare_recovery_shares().unwrap();
    assert!(
        other.status().shares_waiting,
        "the held ones open the seal until the new set is kept"
    );
    other.commit_recovery_shares(prepared).unwrap();
    assert!(other.take_shares().is_err() && !other.status().shares_waiting);

    let first = Keeper::open(&scratch.seal_path(), conf.clone()).unwrap();
    assert_eq!(first.start(Mode::Operator).unwrap(), Start::Unsealed);
    assert!(first.status().shares_waiting);
    let shares = first.take_shares().unwrap();
    assert_eq!(shares.len(), 5);
    assert!(first.take_shares().is_err(), "the shares are read once");
    assert!(!first.status().shares_waiting);
    let seal = file::load(&scratch.seal_path()).unwrap().unwrap();
    assert_eq!((seal.method_kind(), seal.method_text("command")), ("tpm", None));
    let calls = std::fs::read_to_string(scratch.0.join("calls")).unwrap();
    assert_eq!(
        calls.lines().next(),
        Some("encrypt --with-key=tpm2 --tpm2-pcrs=7 --name=moqui-seal - -"),
        "bound to the Secure Boot state"
    );

    // an unattended reboot of the same host unseals itself
    let reboot = Keeper::open(&scratch.seal_path(), conf.clone()).unwrap();
    assert_eq!(reboot.start(Mode::Operator).unwrap(), Start::Unsealed);
    assert_eq!(reboot.status().root_id, first.status().root_id);

    // the TPM refuses: the server waits sealed, and the recovery shares open it
    std::fs::write(scratch.0.join("fail"), "").unwrap();
    let failed = Keeper::open(&scratch.seal_path(), conf.clone()).unwrap();
    assert!(
        matches!(failed.start(Mode::Operator).unwrap(), Start::Waiting(reason) if reason.starts_with("auto-unseal failed"))
    );
    let reason = failed.status().reason;
    assert!(
        reason.contains("no TPM") && reason.contains("moqui operator unseal --recovery"),
        "{reason}"
    );
    let unattended = Keeper::open(&scratch.seal_path(), conf).unwrap();
    assert!(unattended.start(Mode::Unattended).is_err());
    for share in &shares[..3] {
        failed
            .unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert!(failed.is_unsealed());
    assert!(failed.status().reason.is_empty());
}

#[test]
fn a_bundle_restored_on_a_new_runtime_unseals_with_the_recovery_shares() {
    let scratch = Scratch::new();
    let made = keeper(&scratch, "production");
    let issued = init(&made, MethodKind::Shamir, None);
    made.set_bootstrap_secret("embedded-postgres-password", b"a bootstrap password")
        .unwrap();
    made.record_secret_generations(&[("ops-token".to_string(), 3)]).unwrap();
    let bundle = made.export_bundle().unwrap();
    let parsed: Value = serde_json::from_str(&bundle).unwrap();
    assert_eq!(parsed["format"], export::BUNDLE_FORMAT);
    // the keyring made with the seal, named by the bundle and carried in its seal (S1)
    let keyring_id = made.seal_file().unwrap().keyring.unwrap().id;
    assert_eq!(parsed["keyring_id"], Value::String(keyring_id.clone()));
    assert_eq!(parsed["seal"]["keyring"]["id"], Value::String(keyring_id));
    // long enough that no wrapped value has it by chance
    assert!(
        !bundle.contains("a bootstrap password"),
        "the bundle holds wrapped values only"
    );

    let elsewhere = Scratch::new();
    let restored = keeper(&elsewhere, "production");
    let said = restored.restore(&bundle).unwrap();
    assert!(!said.created.is_empty() && !said.other_database, "{said:?}");
    assert!(restored
        .restore(&bundle)
        .unwrap_err()
        .to_string()
        .contains("has a seal already"));
    assert_eq!(restored.status().state, State::Sealed);
    for share in &issued.recovery_shares[..3] {
        restored
            .unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert_eq!(restored.status().root_id, made.status().root_id);
    assert_eq!(restored.seal_file().unwrap().secret_generations["ops-token"], 3);
    assert_eq!(
        restored
            .bootstrap_secret("embedded-postgres-password")
            .unwrap()
            .unwrap()
            .as_slice(),
        b"a bootstrap password"
    );
    assert!(restored.restore("{\"format\": \"other\"}").is_err());
}

/// A restore says when its bundle was made and for which database, and whether the conf here names another; a member of
/// a cluster, with an id of its own, is on the same one.
#[test]
fn a_restore_names_the_bundles_database_and_says_when_it_is_another() {
    let of = |instance: &str, host: &str| SealConf {
        database_identity: serde_json::json!({"instance_id": instance, "database_conf_name": "postgres", "schema_name": "public",
            "host": host, "database": "moqui"}),
        ..SealConf::with_purpose("test")
    };
    let scratch = Scratch::new();
    let made = Keeper::open(&scratch.seal_path(), of("one", "db1")).unwrap();
    init(&made, MethodKind::Shamir, None);
    let bundle = made.export_bundle().unwrap();
    for (conf, other) in [(of("two", "db1"), false), (of("one", "db2"), true)] {
        let elsewhere = Scratch::new();
        let restored = Keeper::open(&elsewhere.seal_path(), conf)
            .unwrap()
            .restore(&bundle)
            .unwrap();
        assert_eq!(restored.database, "moqui schema public on db1 (postgres)");
        assert_eq!(restored.other_database, other);
    }
}

/// New recovery shares while unsealed are authorized by what opens the seal: the passphrase, the method's own shares,
/// or for an automatic method the host's root. Once kept they open the seal, and the ones before do not; until then the
/// ones before do, and a sealed one makes none.
#[cfg(unix)]
#[test]
fn new_recovery_shares_are_made_while_unsealed_by_what_opens_the_seal() {
    let opens = |scratch: &Scratch, shares: &[Zeroizing<String>]| {
        let sealed = reopen(scratch, "test");
        sealed.set_base_delay(std::time::Duration::from_millis(1));
        shares[..3]
            .iter()
            .all(|share| sealed.unseal(UnsealInput::Recovery(share.clone())).is_ok())
            && sealed.is_unsealed()
    };
    let kept = |keeper: &Keeper, auth: &SharesAuth| {
        let (prepared, shares) = keeper.new_recovery_shares(auth).unwrap();
        keeper.commit_recovery_shares(prepared).unwrap();
        shares
    };
    methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
    let secret = |text: &str| Zeroizing::new(text.to_string());

    let scratch = Scratch::new();
    let made = keeper(&scratch, "test");
    made.set_base_delay(std::time::Duration::from_millis(1));
    let first = init(&made, MethodKind::Passphrase, Some("the first passphrase")).recovery_shares;
    let root_id = made.status().root_id;
    assert!(made.new_recovery_shares(&SharesAuth::HostRoot).is_err());
    assert!(made
        .new_recovery_shares(&SharesAuth::Passphrase(secret("another passphrase")))
        .is_err());
    std::thread::sleep(std::time::Duration::from_millis(20));
    let passphrase = SharesAuth::Passphrase(secret("the first passphrase"));
    // made and never kept, as where the operator did not say that they have them
    let (_, shown) = made.new_recovery_shares(&passphrase).unwrap();
    assert!(opens(&scratch, &first) && !opens(&scratch, &shown));
    let renewed = kept(&made, &passphrase);
    assert_eq!((renewed.len(), made.status().root_id), (5, root_id));
    assert!(opens(&scratch, &renewed) && !opens(&scratch, &first));
    made.seal();
    assert!(made
        .new_recovery_shares(&SharesAuth::Passphrase(secret("the first passphrase")))
        .is_err());

    let scratch = Scratch::new();
    let made = keeper(&scratch, "test");
    let issued = init(&made, MethodKind::Shamir, None);
    assert!(made.new_recovery_shares(&SharesAuth::HostRoot).is_err());
    let two = SharesAuth::MethodShares(issued.method_shares[..2].to_vec());
    assert!(made
        .new_recovery_shares(&two)
        .unwrap_err()
        .to_string()
        .contains("2 of the 3"));
    let three = SharesAuth::MethodShares(issued.method_shares[1..4].to_vec());
    let renewed = kept(&made, &three);
    assert!(opens(&scratch, &renewed));

    // an automatic first start whose shares nobody read
    let scratch = Scratch::new();
    let conf = SealConf {
        method: "tpm".to_string(),
        systemd_creds_command: stub_systemd_creds(&scratch.0),
        ..SealConf::with_purpose("production")
    };
    let made = Keeper::open(&scratch.seal_path(), conf).unwrap();
    made.start(Mode::Operator).unwrap();
    assert!(made.status().shares_waiting);
    let renewed = kept(&made, &SharesAuth::HostRoot);
    assert!(!made.status().shares_waiting);
    assert!(opens(&scratch, &renewed));
}

/// The directory a seal is made in is its owner's alone.
#[cfg(unix)]
#[test]
fn a_seal_makes_its_directory_for_its_owner_alone() {
    use std::os::unix::fs::PermissionsExt as _;
    let scratch = Scratch::new();
    let db = scratch.0.join("new").join("db");
    let made = Keeper::open(&db.join("seal.json"), SealConf::with_purpose("dev")).unwrap();
    made.start(Mode::Operator).unwrap();
    assert_eq!(std::fs::metadata(&db).unwrap().permissions().mode() & 0o777, 0o700);
}

/// [`keeper`], for a test whose own variable is named `keeper`.
fn reopen(scratch: &Scratch, purpose: &str) -> Keeper {
    keeper(scratch, purpose)
}

#[cfg(unix)]
#[test]
fn an_unattended_production_boot_never_makes_a_seal_even_with_an_automatic_method() {
    let scratch = Scratch::new();
    let command = stub_systemd_creds(&scratch.0);
    let conf = SealConf {
        method: "tpm".to_string(),
        systemd_creds_command: command,
        ..SealConf::with_purpose("production")
    };
    let tool = Keeper::open(&scratch.seal_path(), conf.clone()).unwrap();
    assert_eq!(tool.start(Mode::Unattended).unwrap(), Start::Unsealed);
    assert!(tool.status().ephemeral);
    assert!(!scratch.seal_path().exists());
    // and no secret is kept under its root key
    assert!(tool.set_bootstrap_secret("x", b"y").is_err());
    // a server on a host with no socket does not start without its seal
    let no_socket = keeper(&scratch, "production");
    assert!(no_socket
        .start(Mode::NoSocket)
        .unwrap_err()
        .to_string()
        .contains("no operator socket"));
    let dev = keeper(&scratch, "dev");
    assert_eq!(dev.start(Mode::NoSocket).unwrap(), Start::Unsealed);
}

#[cfg(unix)]
#[test]
fn a_seal_by_an_operator_lasts_across_a_restart_until_unseal_and_drops_the_held_shares() {
    let scratch = Scratch::new();
    let command = stub_systemd_creds(&scratch.0);
    let conf = SealConf {
        method: "tpm".to_string(),
        systemd_creds_command: command,
        ..SealConf::with_purpose("production")
    };
    let first = Keeper::open(&scratch.seal_path(), conf.clone()).unwrap();
    first.start(Mode::Operator).unwrap();
    assert!(first.status().shares_waiting);
    first.seal();
    assert!(!first.status().shares_waiting, "seal drops the held shares");
    assert!(first.take_shares().is_err());
    // a restart (a new process) with the automatic method stays sealed
    let restarted = Keeper::open(&scratch.seal_path(), conf.clone()).unwrap();
    assert!(matches!(restarted.start(Mode::Operator).unwrap(), Start::Waiting(_)));
    assert!(matches!(restarted.start(Mode::Unattended).unwrap(), Start::Waiting(_)));
    restarted.unseal(UnsealInput::Automatic).unwrap();
    let after = Keeper::open(&scratch.seal_path(), conf).unwrap();
    assert_eq!(after.start(Mode::Operator).unwrap(), Start::Unsealed);
}

#[test]
fn status_answers_while_an_unseal_holds_the_state() {
    let scratch = Scratch::new();
    let keeper = keeper(&scratch, "dev");
    keeper.start(Mode::Operator).unwrap();
    let held = lock(&keeper.inner);
    assert_eq!(keeper.status().state, State::Unsealed);
    assert!(keeper.is_unsealed());
    keeper.abandon();
    drop(held);
}

#[test]
fn writes_from_two_processes_keep_each_others_changes_and_a_stale_rekey_is_refused() {
    let scratch = Scratch::new();
    let first = keeper(&scratch, "production");
    let issued = init(&first, MethodKind::Shamir, None);
    let second = reopen(&scratch, "production");
    for share in &issued.method_shares[..3] {
        second
            .unseal(UnsealInput::Share(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    first.set_bootstrap_secret("a", b"first").unwrap();
    second.set_bootstrap_secret("b", b"second").unwrap();
    let on_disk = file::load(&scratch.seal_path()).unwrap().unwrap();
    assert!(on_disk.bootstrap.contains_key("a") && on_disk.bootstrap.contains_key("b"));
    assert_eq!(first.bootstrap_secret("a").unwrap().unwrap().as_slice(), b"first");
    // the first one rotates the root key; the second, still on the old generation, may not write over it
    first
        .rotate_root(rotate::RotateRoot {
            shares: texts(&issued.recovery_shares[..3]),
            passphrase: None,
        })
        .unwrap();
    assert!(second
        .set_bootstrap_secret("c", b"third")
        .unwrap_err()
        .to_string()
        .contains("another process"));
    assert!(second
        .rekey(rotate::Rekey {
            auth: rotate::RekeyAuth::RecoveryShares(texts(&issued.recovery_shares[..3])),
            method: MethodKind::Shamir,
            passphrase: None,
        })
        .is_err());
}

#[test]
fn a_restore_refuses_a_bundle_that_is_not_sound() {
    let scratch = Scratch::new();
    let made = keeper(&scratch, "production");
    init(&made, MethodKind::Shamir, None);
    let bundle: Value = serde_json::from_str(&made.export_bundle().unwrap()).unwrap();
    let with = |change: &dyn Fn(&mut Value)| {
        let mut changed = bundle.clone();
        change(&mut changed);
        changed.to_string()
    };
    let elsewhere = Scratch::new();
    let restored = keeper(&elsewhere, "production");
    let unknown = with(&|bundle| bundle["seal"]["method"]["kind"] = Value::String("rot13".to_string()));
    assert!(restored.restore(&unknown).is_err());
    let no_recovery = with(&|bundle| {
        bundle["seal"].as_object_mut().unwrap().remove("recovery");
    });
    assert!(restored
        .restore(&no_recovery)
        .unwrap_err()
        .to_string()
        .contains("no recovery"));
    let dev = with(&|bundle| bundle["seal"]["method"]["kind"] = Value::String("dev".to_string()));
    assert!(restored
        .restore(&dev)
        .unwrap_err()
        .to_string()
        .contains("refused on a production instance"));
    assert!(!elsewhere.seal_path().exists());
}

#[test]
fn the_socket_pacing_share_and_tpm_program_settings_come_only_from_the_conf_files() {
    use crate::context::conf_env::{Outcome, Override, Source};
    let conf = moqui_lib::node::MNode::parse_text(
        "conf",
        r#"<moqui-conf><seal socket="db/op.sock" unseal-max-delay-seconds="9"
            systemd-creds-command="/opt/creds"/></moqui-conf>"#,
    )
    .unwrap();
    let from_files = SealConf::from_gate(&conf, &[], &[]).unwrap();
    assert_eq!(
        (
            from_files.socket.as_str(),
            from_files.unseal_max_delay.as_secs(),
            from_files.systemd_creds_command.as_str()
        ),
        ("db/op.sock", 9, "/opt/creds")
    );
    let set_by = |selector: &str, source: Source| Override {
        name: "moqui_conf__seal__x".to_string(),
        source,
        selector: Some(selector.to_string()),
        secret: false,
        outcome: Outcome::Set,
    };
    let overrides = [
        set_by("seal@socket", Source::DotEnv),
        set_by("seal@unseal-max-delay-seconds", Source::Environment),
        set_by("seal@systemd-creds-command", Source::DotEnv),
    ];
    let overridden = SealConf::from_gate(&conf, &overrides, &[]).unwrap();
    assert_eq!(
        (
            overridden.socket.as_str(),
            overridden.unseal_max_delay.as_secs(),
            overridden.systemd_creds_command.as_str()
        ),
        ("", 300, "")
    );
    // the share counts too, each as the last conf file that sets it says; the method may be set outside
    let scratch = Scratch::new();
    let files: Vec<crate::context::ConfFile> = [("first", "7", "4"), ("last", "", "5")]
        .iter()
        .map(|(name, shares, threshold)| {
            let path = scratch.0.join(format!("{name}.xml"));
            std::fs::write(
                &path,
                format!(r#"<moqui-conf><seal shares="{shares}" threshold="{threshold}"/></moqui-conf>"#),
            )
            .unwrap();
            crate::context::ConfFile {
                path,
                role: crate::context::ConfRole::Runtime,
            }
        })
        .collect();
    let merged = moqui_lib::node::MNode::parse_text(
        "conf",
        r#"<moqui-conf><seal method="shamir" shares="2" threshold="2"/></moqui-conf>"#,
    )
    .unwrap();
    let overrides = [
        set_by("seal@method", Source::Environment),
        set_by("seal@shares", Source::DotEnv),
        set_by("seal@threshold", Source::Environment),
    ];
    let counted = SealConf::from_gate(&merged, &overrides, &files).unwrap();
    assert_eq!(
        (counted.shares, counted.threshold, counted.method.as_str()),
        (7, 5, "shamir")
    );
    let relative = moqui_lib::node::MNode::parse_text(
        "conf",
        r#"<moqui-conf><seal systemd-creds-command="creds"/></moqui-conf>"#,
    )
    .unwrap();
    assert!(SealConf::from_conf(&relative).is_err());
}

#[test]
fn a_new_share_set_is_kept_only_when_committed_and_the_proof_key_follows_the_root_key() {
    // a managed instance whose recovery holder was replaced (plans/archive/Vault-Instances.md §4.5, M6)
    let scratch = Scratch::new();
    let made = keeper(&scratch, "test");
    let issued = init(&made, MethodKind::Shamir, None);
    let root_id = made.status().root_id;
    // the unsealed proof's key is derived from the root key: the same while it stays, and none while sealed
    let proof = made.unsealed_proof_seed().unwrap();
    // a set made and dropped (its deliveries refused) changes nothing
    let (dropped, _) = made.prepare_recovery_shares().unwrap();
    drop(dropped);
    assert_eq!(made.seal_file().unwrap().generation, 1);
    // a set made, then kept once the manager took it
    let (prepared, fresh) = made.prepare_recovery_shares().unwrap();
    assert_eq!(fresh.len(), 5);
    assert_eq!(
        made.seal_file().unwrap().generation,
        1,
        "nothing kept before the commit"
    );
    // a set prepared before another change is refused at its commit
    let (stale, _) = made.prepare_recovery_shares().unwrap();
    made.commit_recovery_shares(prepared).unwrap();
    assert!(made.commit_recovery_shares(stale).is_err());
    assert_eq!(made.status().root_id, root_id);
    assert_eq!(made.seal_file().unwrap().generation, 2);
    assert_eq!(made.unsealed_proof_seed().unwrap().as_bytes(), proof.as_bytes());
    made.seal();
    assert!(made.unsealed_proof_seed().is_err());
    // the old shares no longer open the seal; the new ones do
    let reopened = reopen(&scratch, "test");
    reopened.set_base_delay(std::time::Duration::from_millis(1));
    let old = UnsealInput::Recovery(Zeroizing::new(issued.recovery_shares[0].to_string()));
    assert!(reopened.unseal(old).is_err());
    std::thread::sleep(std::time::Duration::from_millis(5));
    for share in &fresh[..3] {
        reopened
            .unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert!(reopened.is_unsealed());
    assert_eq!(reopened.status().root_id, root_id);
    assert_eq!(reopened.unsealed_proof_seed().unwrap().as_bytes(), proof.as_bytes());
    // a rotate-root keeps the old root key's proof seed, which signs the new proof key for the manager, until forgotten
    assert!(reopened.previous_proof_seed().is_none());
    reopened
        .rotate_root(rotate::RotateRoot {
            shares: texts(&fresh[..3]),
            passphrase: None,
        })
        .unwrap();
    assert_eq!(reopened.previous_proof_seed().unwrap().as_bytes(), proof.as_bytes());
    assert_ne!(reopened.unsealed_proof_seed().unwrap().as_bytes(), proof.as_bytes());
    reopened.forget_previous_proof();
    assert!(reopened.previous_proof_seed().is_none());
}

#[test]
fn a_bogus_share_relayed_to_an_unseal_leaves_the_shares_entered_before_it() {
    // a share sealed to a managed instance's unseal key goes to the keeper as an operator's does (M6): one of another
    // split is refused on entry and does not spoil the ones entered before it
    let scratch = Scratch::new();
    let made = keeper(&scratch, "test");
    let issued = init(&made, MethodKind::Shamir, None);
    made.seal();
    let keeper = reopen(&scratch, "test");
    keeper.set_base_delay(std::time::Duration::from_millis(1));
    keeper
        .unseal(UnsealInput::Recovery(Zeroizing::new(
            issued.recovery_shares[0].to_string(),
        )))
        .unwrap();
    assert_eq!(keeper.status().entered, 1);
    assert!(keeper.unseal(UnsealInput::Recovery(foreign_share())).is_err());
    assert!(keeper
        .unseal(UnsealInput::Recovery(Zeroizing::new("not a share".to_string())))
        .is_err());
    assert_eq!(keeper.status().entered, 1, "the refused shares were not kept");
    std::thread::sleep(std::time::Duration::from_millis(10));
    for share in &issued.recovery_shares[1..3] {
        keeper
            .unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())))
            .unwrap();
    }
    assert!(keeper.is_unsealed());
}

fn zoned(scratch: &Scratch, zone: Zone) -> Keeper {
    Keeper::open(
        &scratch.seal_path(),
        SealConf {
            zone,
            ..SealConf::with_purpose("production")
        },
    )
    .unwrap()
}

/// S6 (plans/archive/Sealed-Secrets.md §1): init records the node's zone in seal.json, a conf naming another later is ignored,
/// and an outer node refuses the bundle of an inner or all-in-one seal (and an inner node an outer one), so an edge
/// node never holds the root key or keyring of the system of record.
#[test]
fn the_zone_is_fixed_at_init_and_an_outer_node_refuses_an_inner_seal() {
    let boss = Scratch::new();
    let inner = zoned(&boss, Zone::Inner);
    init(&inner, MethodKind::Shamir, None);
    assert_eq!(inner.seal_file().unwrap().zone(), Zone::Inner);
    let inner_bundle = inner.export_bundle().unwrap();

    // the same seal opened under a conf that names outer: the recorded zone wins
    assert_eq!(zoned(&boss, Zone::Outer).seal_file().unwrap().zone(), Zone::Inner);

    let edge = Scratch::new();
    let outer = zoned(&edge, Zone::Outer);
    let refused = outer.restore(&inner_bundle).unwrap_err().to_string();
    assert!(refused.contains("never share a seal"), "{refused}");
    assert!(file::load(&edge.seal_path()).unwrap().is_none(), "nothing written");
    let all_in_one = Scratch::new();
    let one = zoned(&all_in_one, Zone::AllInOne);
    init(&one, MethodKind::Shamir, None);
    assert!(outer.restore(&one.export_bundle().unwrap()).is_err());

    // an outer node's own seal, and its bundle to another outer member, are its zone's
    init(&outer, MethodKind::Shamir, None);
    let outer_bundle = outer.export_bundle().unwrap();
    assert!(zoned(&Scratch::new(), Zone::Inner).restore(&outer_bundle).is_err());
    zoned(&Scratch::new(), Zone::Outer).restore(&outer_bundle).unwrap();
    // an inner member restores an inner bundle, as a cluster member does
    zoned(&Scratch::new(), Zone::Inner).restore(&inner_bundle).unwrap();
    // a seal from before zones is all-in-one
    let mut old = inner.seal_file().unwrap();
    old.zone = None;
    assert_eq!(old.zone(), Zone::AllInOne);
}

/// S6 (§4: "an edge database dump and its seal.json decrypt no BOSS row"): each zone's seal makes its own keyring, so a
/// value of the system of record copied into an edge node's database, read there under the edge's own seal, does not
/// open.
#[test]
fn a_value_of_the_inner_zone_does_not_open_under_an_outer_nodes_seal() {
    use moqui_lib::object::{to_plain_string, Value};
    let open = |scratch: &Scratch, zone: Zone| {
        let keeper = Keeper::open(
            &scratch.seal_path(),
            SealConf {
                zone,
                ..SealConf::with_purpose("dev")
            },
        )
        .unwrap();
        keeper.start(Mode::Unattended).unwrap();
        let facade = crate::testing::open();
        keyring::install(&facade, Arc::new(keeper));
        facade
    };
    let put = |facade: &crate::entity::EntityFacade, text: &str| {
        let mut held = facade.make_value("moqui.test.TestSecret").unwrap();
        held.set("fooId", Value::string("Z1"));
        held.set("secretText", Value::string(text));
        held.create(facade).unwrap();
    };
    let read = |facade: &crate::entity::EntityFacade| {
        facade
            .find("moqui.test.TestSecret")
            .unwrap()
            .eq("fooId", Value::string("Z1"))
            .use_cache(false)
            .one()
            .unwrap()
            .and_then(|row| row.get("secretText").map(to_plain_string))
            .unwrap_or_default()
    };
    let (boss_dir, edge_dir) = (Scratch::new(), Scratch::new());
    let boss = open(&boss_dir, Zone::Inner);
    let edge = open(&edge_dir, Zone::Outer);
    put(&boss, "a card number of the system of record");
    put(&edge, "an edge value");
    let stored = boss
        .find("moqui.test.TestSecret")
        .unwrap()
        .eq("fooId", Value::string("Z1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    let stored = stored
        .sealed_field("secretText")
        .expect("held sealed")
        .stored
        .to_string();
    assert!(stored.starts_with("v2:"), "{stored}");
    // the edge's dump with the system of record's value in it, read under the edge's seal
    crate::entity::exec::execute_tx(
        &edge.transactions_for("moqui.test.TestSecret").unwrap(),
        "UPDATE \"test_secret\" SET \"secret_text\" = ? WHERE \"foo_id\" = ?",
        &[Value::string(stored), Value::string("Z1")],
    )
    .unwrap();
    let opened = read(&edge);
    assert_ne!(opened, "a card number of the system of record");
    // a secret BOSS replicates (a trunk's authJson) is stored on the edge under the edge's own keyring, bound to the
    // replica row's own key, never in the system of record's form
    let mut replica = edge.make_value("moqui.edge.EdgeReplicaValue").unwrap();
    for (name, value) in [
        ("pairedNodeId", "N1"),
        ("setName", "trunks"),
        ("entityName", "moqui.call.SipTrunk"),
        ("pkHash", "H1"),
        ("pkJson", "{\"trunkId\":\"T1\"}"),
        ("fieldsJson", "{\"authJson\":\"{\\\"password\\\":\\\"p\\\"}\"}"),
    ] {
        replica.set(name, Value::string(value));
    }
    replica.create(&edge).unwrap();
    let held = edge
        .find("moqui.edge.EdgeReplicaValue")
        .unwrap()
        .eq("pkHash", Value::string("H1"))
        .use_cache(false)
        .one()
        .unwrap()
        .unwrap();
    let sealed = held.sealed_field("fieldsJson").expect("held sealed");
    assert!(sealed.stored.starts_with("v2:field."), "{}", sealed.stored);
    assert!(!sealed.stored.contains("password"));
    assert!(to_plain_string(held.get("fieldsJson").unwrap()).contains("authJson"));
    assert_eq!(opened, moqui_entity::entity::field_rw::decrypt_failed());
    assert_eq!(read(&boss), "a card number of the system of record");
}

/// A `rotate-root` on a member of a cluster with other live members is refused, naming them, unless forced; a lone
/// server's goes on (plans/archive/Sealed-Secrets.md §3.3).
#[test]
fn rotate_root_is_refused_on_a_cluster_member_unless_forced() {
    let peers = vec!["m2".to_string(), "m3".to_string()];
    let refused = rotate::cluster_refusal(&peers, false).unwrap();
    assert!(refused.message().contains("m2, m3"), "{refused}");
    assert!(rotate::cluster_refusal(&peers, true).is_none());
    assert!(rotate::cluster_refusal(&[], false).is_none());
}

/// The check before `rotate-root` fails closed: members that could not be read, or a server that does not serve yet
/// (nothing to read them from), refuse unless forced; a read with no other member goes on, and one with members is
/// [`rotate::cluster_refusal`]'s answer.
#[test]
fn rotate_root_is_refused_when_the_cluster_members_cannot_be_read() {
    let failed = || Some(Err(Error::new("no database")));
    let refused = rotate::cluster_check(failed(), false).unwrap_err();
    assert!(refused.message().contains("no database"), "{refused}");
    assert!(rotate::cluster_check(failed(), true).unwrap().is_empty());
    let unread = rotate::cluster_check(None, false).unwrap_err();
    assert!(unread.message().contains("does not serve yet"), "{unread}");
    assert!(rotate::cluster_check(None, true).unwrap().is_empty());
    assert!(rotate::cluster_check(Some(Ok(Vec::new())), false).unwrap().is_empty());
    let peers = || Some(Ok(vec!["m2".to_string()]));
    assert!(rotate::cluster_check(peers(), false).is_err());
    assert_eq!(rotate::cluster_check(peers(), true).unwrap(), vec!["m2".to_string()]);
}

const MAC_PASSPHRASE: &str = "correct horse battery";

/// Each recovery share of `shares` in turn, the last answer.
fn enter_recovery(keeper: &Keeper, shares: &[Zeroizing<String>]) -> Result<Status, Error> {
    let mut last = Err(Error::new("no share entered"));
    for share in shares {
        last = keeper.unseal(UnsealInput::Recovery(Zeroizing::new(share.to_string())));
    }
    last
}

/// `seal.json` as the keeper wrote it, its MAC set: an edit of a field outside the wrapped values, made without the
/// root key (its zone, `v2_only`, generation, keyring generations, the method's settings or kind), is refused at the
/// next unseal by the recovery shares, and by the passphrase where the passphrase still unwraps the root key.
#[test]
fn a_seal_file_edited_outside_the_keeper_is_refused() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let made = keeper(&scratch, "test");
    let issued = init(&made, MethodKind::Passphrase, Some(MAC_PASSPHRASE));
    drop(made);
    let written = std::fs::read_to_string(scratch.seal_path()).unwrap();
    assert!(SealFile::parse(&written).unwrap().mac.is_some());
    type Edit = Box<dyn Fn(&mut SealFile)>;
    let edits: Vec<(&str, bool, Edit)> = vec![
        ("zone", true, Box::new(|seal| seal.zone = Some("outer".to_string()))),
        (
            "v2_only",
            true,
            Box::new(|seal| {
                seal.v2_only.insert("moqui.Some".to_string());
            }),
        ),
        ("generation", true, Box::new(|seal| seal.generation += 5)),
        (
            "keyring",
            true,
            Box::new(|seal| {
                let keyring = seal.keyring.as_mut().unwrap();
                keyring.generations.insert("field".to_string(), 9);
            }),
        ),
        // the passphrase's cost is in its key's derivation, so the passphrase no longer unwraps the root key
        (
            "method setting",
            false,
            Box::new(|seal| drop(seal.method.insert("t".to_string(), Value::from(9)))),
        ),
        ("mac", true, Box::new(|seal| seal.mac = Some(encode(&[7_u8; 32])))),
    ];
    for (what, passphrase_opens, edit) in edits {
        let mut seal = SealFile::parse(&written).unwrap();
        edit(&mut seal);
        file::stage_as_is(&scratch.seal_path(), &seal)
            .unwrap()
            .commit()
            .unwrap();
        let keeper = reopen(&scratch, "test");
        keeper.set_base_delay(Duration::from_millis(1));
        let by_passphrase = keeper
            .unseal(UnsealInput::Passphrase(Zeroizing::new(MAC_PASSPHRASE.to_string())))
            .unwrap_err()
            .to_string();
        assert_eq!(
            by_passphrase.contains("changed outside the keeper"),
            passphrase_opens,
            "{what}: {by_passphrase}"
        );
        std::thread::sleep(Duration::from_millis(5));
        let by_shares = enter_recovery(&keeper, &issued.recovery_shares[..3])
            .unwrap_err()
            .to_string();
        assert!(by_shares.contains("changed outside the keeper"), "{what}: {by_shares}");
        assert!(!keeper.is_unsealed(), "{what}");
    }
    std::fs::write(scratch.seal_path(), &written).unwrap();
    let keeper = reopen(&scratch, "test");
    keeper
        .unseal(UnsealInput::Passphrase(Zeroizing::new(MAC_PASSPHRASE.to_string())))
        .unwrap();
    assert!(keeper.is_unsealed());
}

/// A seal written before its MAC: the dev seal gets one at its next start; any other is refused by its method and
/// opened by its recovery shares, which write it, and its method opens it after.
#[test]
fn a_seal_written_before_its_mac_gets_one_as_dev_or_by_its_recovery_shares() {
    cheap_passphrases();
    let strip = |scratch: &Scratch| {
        let mut seal = file::load(&scratch.seal_path()).unwrap().unwrap();
        seal.mac = None;
        file::stage_as_is(&scratch.seal_path(), &seal)
            .unwrap()
            .commit()
            .unwrap();
    };
    let dev = Scratch::new();
    keeper(&dev, "dev").start(Mode::Operator).unwrap();
    strip(&dev);
    assert_eq!(reopen(&dev, "dev").start(Mode::Operator).unwrap(), Start::Unsealed);
    assert!(file::load(&dev.seal_path()).unwrap().unwrap().mac.is_some());

    let scratch = Scratch::new();
    let issued = init(&keeper(&scratch, "test"), MethodKind::Passphrase, Some(MAC_PASSPHRASE));
    strip(&scratch);
    let keeper = reopen(&scratch, "test");
    let refused = keeper
        .unseal(UnsealInput::Passphrase(Zeroizing::new(MAC_PASSPHRASE.to_string())))
        .unwrap_err()
        .to_string();
    assert!(
        refused.contains("has no MAC") && refused.contains("--recovery"),
        "{refused}"
    );
    enter_recovery(&keeper, &issued.recovery_shares[2..5]).unwrap();
    assert!(keeper.is_unsealed());
    assert!(file::load(&scratch.seal_path()).unwrap().unwrap().mac.is_some());
    let next = reopen(&scratch, "test");
    next.unseal(UnsealInput::Passphrase(Zeroizing::new(MAC_PASSPHRASE.to_string())))
        .unwrap();
    assert!(next.is_unsealed());
}

/// What another process that holds the root key wrote (an operator command beside the server) is taken before the next
/// write here, and every write leaves a file whose MAC matches, so the seal opens by its method after each.
#[test]
fn a_write_takes_what_another_holder_of_the_root_key_wrote_and_signs_the_file_again() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let first = keeper(&scratch, "test");
    let issued = init(&first, MethodKind::Passphrase, Some(MAC_PASSPHRASE));
    let open = || {
        let keeper = reopen(&scratch, "test");
        keeper
            .unseal(UnsealInput::Passphrase(Zeroizing::new(MAC_PASSPHRASE.to_string())))
            .unwrap();
        keeper
    };
    let second = open();
    second.set_bootstrap_secret("a", b"first").unwrap();
    second.mark_v2_only("moqui.test.One").unwrap();
    first.set_bootstrap_secret("b", b"second").unwrap();
    assert!(first.is_v2_only("moqui.test.One"));
    let third = open();
    assert_eq!(third.bootstrap_secret("a").unwrap().unwrap().as_slice(), b"first");
    assert_eq!(third.bootstrap_secret("b").unwrap().unwrap().as_slice(), b"second");
    // a new root key goes under the method the seal had
    first
        .rotate_root(rotate::RotateRoot {
            shares: texts(&issued.recovery_shares[..3]),
            passphrase: Some(Zeroizing::new(MAC_PASSPHRASE.to_string())),
        })
        .unwrap();
    assert_eq!(first.seal_file().unwrap().method_kind(), MethodKind::Passphrase.name());
    assert_eq!(open().bootstrap_secret("b").unwrap().unwrap().as_slice(), b"second");
}

/// A recovery bundle carries the seal's MAC, and the seal it restores opens by its method.
#[test]
fn a_bundle_carries_the_seal_files_mac() {
    cheap_passphrases();
    let scratch = Scratch::new();
    let made = keeper(&scratch, "test");
    init(&made, MethodKind::Passphrase, Some(MAC_PASSPHRASE));
    let bundle: Value = serde_json::from_str(&made.export_bundle().unwrap()).unwrap();
    let mac = bundle["seal"]["mac"].as_str().unwrap().to_string();
    assert_eq!(Some(mac), made.seal_file().unwrap().mac);
    let other = Scratch::new();
    let restored = keeper(&other, "test");
    restored.restore(&bundle.to_string()).unwrap();
    restored
        .unseal(UnsealInput::Passphrase(Zeroizing::new(MAC_PASSPHRASE.to_string())))
        .unwrap();
    assert!(restored.is_unsealed());
}
