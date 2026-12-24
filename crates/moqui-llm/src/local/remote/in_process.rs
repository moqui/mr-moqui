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

//! The helper's loop (`moqui_ml_helper::serve`) on a thread of the test's own process, over pipes, as the supervisor's
//! [`Spawn`]: the regression tests of the built-in engine run the real engine, the protocol and the supervision, with
//! no binary to build first and the test's own engine hooks (its memory, its log). The binary itself is the
//! integration test's (`tests/ml_helper.rs`).

use std::sync::{Arc, Mutex};

use moqui_helper::process::{HelperChild, HelperProcess, Spawn};
use moqui_ml::session::EngineHooks;

/// Starts the helper's loop in this process with `hooks`, of this build.
pub(crate) fn in_process(hooks: EngineHooks) -> Arc<dyn Spawn> {
    in_process_of(hooks, moqui_ml_helper::REVISION)
}

/// Starts the helper's loop in this process with `hooks`, saying it was built from the source `revision`: one other than
/// the server's stands for a helper left from another build.
pub(crate) fn in_process_of(hooks: EngineHooks, revision: &str) -> Arc<dyn Spawn> {
    Arc::new(InProcess {
        hooks,
        revision: revision.to_string(),
        gpus: Vec::new(),
    })
}

/// Starts the helper's loop in this process with `hooks`, its hello naming `gpus` after the CPU (a test's claim: a
/// session set to one opens it as this build can, a CPU build failing to).
pub(crate) fn in_process_with(hooks: EngineHooks, gpus: Vec<moqui_ml_proto::message::DeviceInfo>) -> Arc<dyn Spawn> {
    Arc::new(InProcess {
        hooks,
        revision: moqui_ml_helper::REVISION.to_string(),
        gpus,
    })
}

struct InProcess {
    hooks: EngineHooks,
    revision: String,
    gpus: Vec<moqui_ml_proto::message::DeviceInfo>,
}

struct Child {
    exit: Arc<Mutex<Option<i32>>>,
}

impl HelperChild for Child {
    fn try_exit(&mut self) -> Option<Option<i32>> {
        self.exit.lock().unwrap().map(Some)
    }

    /// Its input is closed by now (the supervisor drops it first), which ends the loop: nothing more to do.
    fn kill(&mut self) {}
}

impl Spawn for InProcess {
    fn spawn(&self, _args: &[String]) -> std::io::Result<HelperProcess> {
        let (stdin_read, stdin_write) = std::io::pipe()?;
        let (out_read, out_write) = std::io::pipe()?;
        let exit = Arc::new(Mutex::new(None));
        let thread_exit = Arc::clone(&exit);
        let options = moqui_ml_helper::Options {
            version: moqui_ml_helper::VERSION.to_string(),
            revision: self.revision.clone(),
            confine: false,
            hooks: Some(self.hooks.clone()),
            devices: Some(
                std::iter::once(moqui_ml_proto::message::DeviceInfo {
                    kind: moqui_ml_proto::types::DeviceKind::Cpu.into(),
                    name: "cpu".to_string(),
                    total_bytes: None,
                    free_bytes: None,
                    bf16: None,
                    integrated: None,
                    beats_cpu: None,
                })
                .chain(self.gpus.iter().cloned())
                .collect(),
            ),
            // its GPUs are names in a list: none is opened, and none is lost
            lost_gpu: || None,
        };
        std::thread::Builder::new()
            .name("ml-helper-in-process".to_string())
            .spawn(move || {
                let code = moqui_ml_helper::serve(stdin_read, out_write, options);
                *thread_exit.lock().unwrap() = Some(code);
            })?;
        Ok(HelperProcess {
            stdin: Box::new(stdin_write),
            stdout: Box::new(out_read),
            stderr: None,
            child: Box::new(Child { exit }),
        })
    }

    fn program(&self) -> String {
        "moqui-ml-helper (in process)".to_string()
    }
}
