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

//! The seal of `moqui save-db` and `load-save` (plans/archive/Sealed-Secrets.md §3.3): they boot no runtime, and read the
//! embedded cluster's passwords from its seal. It is opened here, before either changes anything, as the gate of a boot
//! opens it: with the runtime's merged conf, which names what the `kms` and `transit` methods ask, and at a terminal by
//! asking the operator there ([`moqui_core::seal::terminal`]).

use std::path::Path;

use moqui_core::seal::{file, keeper_of, open_unattended, GateRequest, MethodKind, UnsealHook};

/// Open the seal of `runtime`, by `terminal` where this process asks at one, else with no operator. A seal that stays
/// closed is not an error here: the command reads the cluster's `pgpass` where it has one, and says so where not. Left
/// to the command as they are: no seal; one this process holds already, as the desktop app's child process does; with no
/// `terminal`, one that only an operator opens; and the dev seal, which opens by itself, or on a production instance not
/// at all. Its production seal is not offered here as `moqui load` offers it: a backup makes no seal, and a standby
/// takes the first machine's from its recovery bundle, which goes on a runtime with no seal only.
pub(crate) fn open(runtime: &Path, framework: &Path, terminal: Option<UnsealHook>) {
    let path = file::path_in(runtime);
    if !path.exists() || keeper_of(runtime).is_some() {
        return;
    }
    // a file that is not read is the command's to report
    let Some(method) = file::load(&path)
        .ok()
        .flatten()
        .and_then(|seal| MethodKind::parse(seal.method_kind()).ok())
    else {
        return;
    };
    if method == MethodKind::Dev || (terminal.is_none() && !method.automatic()) {
        return;
    }
    let gate = match moqui_core::context::gate_conf(framework, runtime) {
        Ok(gate) => gate,
        Err(err) => {
            eprintln!("The seal is not opened with the runtime's conf, which does not merge: {err}");
            return;
        }
    };
    let request = GateRequest {
        runtime_dir: runtime,
        conf: &gate.conf,
        overrides: &gate.overrides,
        conf_files: &gate.files,
    };
    match terminal {
        Some(terminal) => {
            if let Err(err) = terminal(&request) {
                eprintln!("{err}. Going on with the cluster's own pgpass, where it has one.");
            }
        }
        // the command says why it stayed closed
        None => drop(open_unattended(&request)),
    }
}

#[cfg(all(test, feature = "embedded-postgres", feature = "vault"))]
#[path = "dump_seal_tests.rs"]
mod tests;
