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
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use moqui_core::context::Error;
use moqui_core::seal::{file, keeper_of, Init, Keeper, MethodKind, Mode, SealConf, UnsealHook, UnsealInput};
use zeroize::Zeroizing;

const PASSPHRASE: &str = "the standby's passphrase";

/// A runtime of its own with `conf` as its `MoquiConf.xml`; removed when dropped.
struct Runtime(PathBuf);

impl Runtime {
    fn new(label: &str, conf: &str) -> Self {
        moqui_core::seal::methods::passphrase::set_cost_for_tests(moqui_vault::kdf::Argon2Params::FLOOR);
        let dir = std::env::temp_dir().join(format!("moqui-dump-seal-{label}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("db")).unwrap();
        std::fs::write(dir.join("MoquiConf.xml"), format!("<moqui-conf>{conf}</moqui-conf>")).unwrap();
        Self(std::fs::canonicalize(dir).unwrap())
    }

    /// Make the seal by `method` with a keeper that is not this process's: the commands find it closed.
    fn seal(&self, method: MethodKind, conf: SealConf) {
        let keeper = Keeper::open(&file::path_in(&self.0), conf).unwrap();
        let passphrase = (method == MethodKind::Passphrase).then(|| Zeroizing::new(PASSPHRASE.to_string()));
        keeper.init(Init { method, passphrase }).unwrap();
    }

    fn open(&self, terminal: Option<UnsealHook>) {
        let framework = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
        super::open(&self.0, &framework, terminal);
    }

    fn unsealed(&self) -> bool {
        keeper_of(&self.0).is_some_and(|keeper| keeper.is_unsealed())
    }

    /// `load-save` of a dump that is not there, which reads the cluster's passwords first: its error.
    fn restore(&self) -> String {
        let cluster = self.0.join("db/embedded");
        let refused = crate::db::embedded::load_save_with(&self.0, &cluster, &self.0.join("moqui.dump"), None);
        assert!(!cluster.join("data").exists(), "a cluster was made");
        refused.unwrap_err().to_string()
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// An operator at a terminal who enters `passphrase`, or gives up, and how often they were asked.
fn operator(passphrase: Option<&'static str>) -> (UnsealHook, Arc<AtomicUsize>) {
    let asked = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let hook: UnsealHook = Arc::new(move |request| {
        count.fetch_add(1, Ordering::SeqCst);
        let keeper = request.keeper()?;
        let passphrase = passphrase.ok_or_else(|| Error::new("the prompt was closed"))?;
        keeper
            .unseal(UnsealInput::Passphrase(Zeroizing::new(passphrase.to_string())))
            .map(drop)
    });
    (hook, asked)
}

/// At a terminal the operator is asked for a passphrase seal, once in a process. With none it is left closed, and
/// nothing is asked.
#[test]
fn a_passphrase_seal_is_asked_for_at_a_terminal_once() {
    let runtime = Runtime::new("asked", r#"<instance purpose="test"/>"#);
    runtime.seal(MethodKind::Passphrase, SealConf::with_purpose("test"));
    runtime.open(None);
    assert!(keeper_of(&runtime.0).is_none());

    let (terminal, asked) = operator(Some(PASSPHRASE));
    runtime.open(Some(Arc::clone(&terminal)));
    assert!(runtime.unsealed());
    runtime.open(Some(terminal));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
}

/// An operator who gives up leaves the command as it is with no terminal: an error before a cluster is made, where that
/// has no `pgpass`.
#[test]
fn a_seal_nobody_opened_stops_the_restore_before_it_makes_a_cluster() {
    let runtime = Runtime::new("given-up", r#"<instance purpose="test"/>"#);
    runtime.seal(MethodKind::Passphrase, SealConf::with_purpose("test"));
    let (terminal, asked) = operator(None);
    runtime.open(Some(terminal));
    assert_eq!(asked.load(Ordering::SeqCst), 1);
    let refused = runtime.restore();
    assert!(
        refused.contains("is closed") && refused.contains("no pgpass"),
        "{refused}"
    );
}

/// The dev seal is the command's own to open, and a terminal is not asked: the production seal of a runtime with one is
/// not made here. Nor is one asked where there is no seal.
#[test]
fn a_dev_seal_and_no_seal_ask_nothing() {
    let runtime = Runtime::new("dev", r#"<instance purpose="production"/>"#);
    let (terminal, asked) = operator(None);
    runtime.open(Some(Arc::clone(&terminal)));
    let keeper = Keeper::open(&file::path_in(&runtime.0), SealConf::with_purpose("dev")).unwrap();
    keeper.start(Mode::Operator).unwrap();
    runtime.open(Some(terminal));
    assert_eq!(asked.load(Ordering::SeqCst), 0);
    assert!(keeper_of(&runtime.0).is_none());
}

/// A runtime whose `tpm` seal is made by a stub of `systemd-creds` in it, which only its conf names; `opens` whether the
/// stub still answers a decryption.
#[cfg(unix)]
fn stub_tpm(label: &str, opens: bool) -> Runtime {
    use std::os::unix::fs::PermissionsExt as _;
    let runtime = Runtime::new(label, "");
    let program = runtime.0.join("creds");
    // a credential's headers: a key of the TPM2, the sizes, the IV, PCR 7, and the rest of the TPM2's
    let mut header = vec![
        0x0c, 0x7c, 0xc0, 0x7b, 0x11, 0x76, 0x45, 0x91, 0x9c, 0x4b, 0x0b, 0xea, 0x08, 0xbc, 0x20, 0xfe,
    ];
    for size in [32_u32, 1, 12, 16] {
        header.extend(size.to_le_bytes());
    }
    header.resize(48, 0xff);
    header.extend((1_u64 << 7).to_le_bytes());
    header.resize(72, 0);
    std::fs::write(runtime.0.join("creds.credential"), moqui_core::seal::encode(&header)).unwrap();
    std::fs::write(
        &program,
        "#!/bin/sh\ncase $1 in\nencrypt) cat >\"$0.key\"; cat \"$0.credential\" ;;\ndecrypt) cat >/dev/null; cat \
         \"$0.key\" ;;\nesac\n",
    )
    .unwrap();
    std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o700)).unwrap();
    let command = program.display().to_string();
    std::fs::write(
        runtime.0.join("MoquiConf.xml"),
        format!(r#"<moqui-conf><instance purpose="test"/><seal systemd-creds-command="{command}"/></moqui-conf>"#),
    )
    .unwrap();
    let mut conf = SealConf::with_purpose("test");
    conf.systemd_creds_command = command;
    runtime.seal(MethodKind::Tpm, conf);
    if !opens {
        std::fs::remove_file(runtime.0.join("creds.key")).unwrap();
    }
    runtime
}

/// With no terminal an automatic method opens the seal by what the runtime's conf names for it, and one that fails
/// says why.
#[cfg(unix)]
#[test]
fn an_automatic_method_opens_by_the_conf_with_no_terminal() {
    let runtime = stub_tpm("automatic", true);
    runtime.open(None);
    assert!(runtime.unsealed());

    let runtime = stub_tpm("failing", false);
    runtime.open(None);
    let refused = runtime.restore();
    assert!(
        refused.contains("auto-unseal failed") && refused.contains("no pgpass"),
        "{refused}"
    );
}
