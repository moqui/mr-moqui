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
use std::sync::atomic::{AtomicU64, Ordering};

use moqui_lib::node::MNode;

use super::*;
use crate::context::conf_env::{Outcome, Override, Source};
use crate::context::{ConfFile, ConfRole};
use crate::seal::{Keeper, Mode, SealConf};

/// A runtime directory of its own, with a default conf and a runtime conf, removed when dropped.
struct Runtime(PathBuf);

impl Runtime {
    fn new(runtime_conf: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "moqui-seal-report-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("db")).unwrap();
        std::fs::write(
            dir.join("MoquiDefaultConf.xml"),
            r#"<moqui-conf><instance purpose="production"/></moqui-conf>"#,
        )
        .unwrap();
        std::fs::write(dir.join("MoquiConf.xml"), runtime_conf).unwrap();
        Self(dir)
    }

    fn files(&self) -> Vec<ConfFile> {
        vec![
            ConfFile {
                path: self.0.join("MoquiDefaultConf.xml"),
                role: ConfRole::Default,
            },
            ConfFile {
                path: self.0.join("MoquiConf.xml"),
                role: ConfRole::Runtime,
            },
        ]
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for Runtime {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn merged(purpose: &str) -> MNode {
    MNode::parse_text(
        "merged",
        &format!(r#"<moqui-conf><instance purpose="{purpose}"/></moqui-conf>"#),
    )
    .unwrap()
}

/// The dev seal on a production instance: the report names each file read by its full path, what the seal file holds
/// (never its key), where the purpose was set, and the rekey that goes on, with the runtime conf to change instead.
#[test]
fn the_dev_seal_on_production_names_the_files_the_purpose_and_the_rekey() {
    let runtime = Runtime::new("<moqui-conf/>");
    let dev = Keeper::open(&file::path_in(runtime.path()), SealConf::with_purpose("dev")).unwrap();
    dev.start(Mode::Operator).unwrap();
    let key = dev.seal_file().unwrap().method["key"].as_str().unwrap().to_string();
    drop(dev);
    let files = runtime.files();
    let conf = merged("production");
    let request = GateRequest {
        runtime_dir: runtime.path(),
        conf: &conf,
        overrides: &[],
        conf_files: &files,
    };
    let text = report(
        &request,
        Opener::Unattended,
        "the dev seal is refused on a production instance",
    );
    let seal = file::path_in(runtime.path());
    assert!(
        text.contains(&format!("The seal of {} is not open", runtime.path().display())),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "{}: the dev seal (its root key is in the file itself)",
            seal.display()
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "{}: not there",
            seal.with_file_name("sealed-by-operator").display()
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "instance@purpose = production, set in {}",
            runtime.path().join("MoquiDefaultConf.xml").display()
        )),
        "{text}"
    );
    assert!(text.contains("moqui operator rekey --method passphrase"), "{text}");
    assert!(
        text.contains(&format!(
            "set instance@purpose (dev or test) in {}",
            runtime.path().join("MoquiConf.xml").display()
        )),
        "{text}"
    );
    assert!(text.contains("a command with no operator"), "{text}");
    assert!(!text.contains(&key), "the dev seal's key stays out of the report");
}

/// The purpose's source: the last conf file that sets it, or the environment name that set it over the files.
#[test]
fn the_purpose_comes_from_the_last_file_that_sets_it_or_an_environment_name() {
    let runtime = Runtime::new(r#"<moqui-conf><instance purpose="production"/></moqui-conf>"#);
    let files = runtime.files();
    let conf = merged("production");
    let request = GateRequest {
        runtime_dir: runtime.path(),
        conf: &conf,
        overrides: &[],
        conf_files: &files,
    };
    let text = report(&request, Opener::Hook, "sealed");
    assert!(
        text.contains(&format!("set in {}", runtime.path().join("MoquiConf.xml").display())),
        "{text}"
    );
    assert!(
        text.contains("operator.sock"),
        "a server's report names its socket: {text}"
    );
    // no seal yet on production: init, with no server needed
    assert!(text.contains("operator init --method passphrase"), "{text}");

    let overrides = [Override {
        name: "moqui_conf__instance__purpose".to_string(),
        source: Source::Environment,
        selector: Some("instance@purpose".to_string()),
        secret: false,
        outcome: Outcome::Set,
    }];
    let request = GateRequest {
        overrides: &overrides,
        ..request
    };
    let text = report(&request, Opener::Terminal, "sealed");
    assert!(
        text.contains("set by moqui_conf__instance__purpose in the environment"),
        "{text}"
    );
}

/// A seal file that does not parse: its error, and the way back by a backup or the recovery bundle.
#[test]
fn a_seal_file_that_cannot_be_read_is_named_with_its_error() {
    let runtime = Runtime::new("<moqui-conf/>");
    std::fs::write(file::path_in(runtime.path()), "not json").unwrap();
    let files = runtime.files();
    let conf = merged("production");
    let request = GateRequest {
        runtime_dir: runtime.path(),
        conf: &conf,
        overrides: &[],
        conf_files: &files,
    };
    let text = report(&request, Opener::Unattended, "seal.json does not parse");
    assert!(text.contains("cannot be read"), "{text}");
    assert!(text.contains("operator init --from FILE"), "{text}");
}
