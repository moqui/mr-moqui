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

//! Which helper program runs the engine (`ml@helper`, plans/archive/ML-Helper.md §2.1, H7; plans/archive/Candle-Vulkan.md V6):
//! `auto` takes the CUDA helper when it is installed and its hello reports a working CUDA GPU, else the default helper,
//! which has Metal on macOS and candle's Vulkan where it was built with `glslc` (its own `ml@device` `auto` then takes
//! a discrete Vulkan GPU, an integrated one that won its probe against the CPU, or the CPU). A CUDA helper whose hello
//! names an engine this server does not know is passed over. Any other value is a program's name or path: a name
//! (`moqui-ml-helper-cuda`) is looked for as `auto`'s are, beside the server's own executable first, then on the `PATH`
//! (moqui-helper's lookup); a path is used as it is. The CUDA helper is tried by [`probe`]: started, its hello read and
//! agreed, its input closed.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use moqui_helper::lookup::helper_command;
use moqui_helper::process::{CommandSpawn, Spawn};
use moqui_ml_proto::frame::read_frame;
use moqui_ml_proto::message::{read_hello, Hello};
use moqui_ml_proto::types::DeviceKind;

/// The default helper: the CPU, with Metal and Accelerate on macOS and candle's Vulkan where it was built with
/// `glslc`.
pub const CPU_HELPER: &str = "moqui-ml-helper";
/// candle's CUDA build of the helper.
pub const CUDA_HELPER: &str = "moqui-ml-helper-cuda";

/// How long a probed helper has to say hello.
const PROBE_WAIT: Duration = Duration::from_secs(60);

/// The program chosen, and its hello when it was probed.
#[derive(Clone, Debug)]
pub struct Chosen {
    pub program: String,
    pub hello: Option<Hello>,
}

/// The program `ml@helper`'s value `helper` names (see the module notes).
pub fn choose(helper: &str) -> Chosen {
    let helper = helper.trim();
    if !(helper.is_empty() || helper.eq_ignore_ascii_case("auto")) {
        let exe = std::env::current_exe().ok();
        let program = named(helper, exe.as_deref());
        tracing::info!("ml@helper: {program}");
        return Chosen { program, hello: None };
    }
    let program = helper_command("", CUDA_HELPER);
    if installed(&program) {
        match probe(&program) {
            Ok(hello) => match passed_over(&hello) {
                None => {
                    tracing::info!("ml@helper auto: {program}, whose CUDA GPU works");
                    return Chosen {
                        program,
                        hello: Some(hello),
                    };
                }
                Some(why) => tracing::info!("ml@helper auto: {program} {why}; passed over"),
            },
            Err(why) => tracing::warn!("ml@helper auto: {program} did not say hello ({why}); passed over"),
        }
    }
    let program = helper_command("", CPU_HELPER);
    tracing::info!("ml@helper auto: {program}, the default helper");
    Chosen { program, hello: None }
}

/// Why `auto` passes over the CUDA helper whose hello is `hello`, which must report a CUDA GPU on an engine this server
/// knows; `None` when it is taken.
fn passed_over(hello: &Hello) -> Option<String> {
    if !hello.engine.known() {
        return Some(format!(
            "computes on {}, an engine this server does not know",
            hello.engine.as_str()
        ));
    }
    if has_cuda(hello) {
        return None;
    }
    Some("found no working CUDA GPU".to_string())
}

/// A program `ml@helper` names, for the server's executable `exe`: a name beside it when it is there, else on the
/// `PATH`; a path as it is.
fn named(helper: &str, exe: Option<&Path>) -> String {
    if Path::new(helper).components().count() > 1 {
        return helper.to_string();
    }
    moqui_helper::lookup::helper_program("", helper, exe)
}

/// Whether `hello` reports a CUDA GPU.
fn has_cuda(hello: &Hello) -> bool {
    hello
        .devices
        .iter()
        .any(|device| matches!(device.kind.known(), Some(DeviceKind::Cuda(_))))
}

/// Whether `program` (a path, or a name on the `PATH`) is there to run.
pub fn installed(program: &str) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return path.is_file();
    }
    std::env::var_os("PATH").is_some_and(|paths| {
        std::env::split_paths(&paths).any(|dir| {
            let file = dir.join(format!("{program}{}", std::env::consts::EXE_SUFFIX));
            file.is_file()
        })
    })
}

/// `program`'s hello: started (with the scrubbed environment every helper gets), its first frame read and its
/// versions agreed, then its input closed, which ends it (killed if it does not end).
///
/// # Errors
///
/// It did not start, said no hello in [`PROBE_WAIT`], or speaks another protocol version.
pub fn probe(program: &str) -> Result<Hello, String> {
    let spawn = CommandSpawn {
        program: program.to_string(),
        env: Vec::new(),
    };
    let process = spawn.spawn(&[]).map_err(|error| error.to_string())?;
    // its log is not read: dropped, so a helper that logs much is not held on a full pipe
    drop(process.stderr);
    let mut child = process.child;
    let mut stdout = process.stdout;
    let (tx, rx) = mpsc::channel();
    let reader = std::thread::Builder::new()
        .name("ml-helper-probe".to_string())
        .spawn(move || {
            let _ = tx.send(read_frame(&mut stdout));
            // the rest of its output (nothing, once its input closes) read to its end
            let mut rest = Vec::new();
            let _ = stdout.read_to_end(&mut rest);
        });
    if let Err(error) = reader {
        child.kill();
        return Err(error.to_string());
    }
    let frame = rx.recv_timeout(PROBE_WAIT);
    drop(process.stdin);
    let hello = match frame {
        Ok(Ok(Some(frame))) => read_hello(&frame)
            .map(|(hello, _)| hello)
            .map_err(|error| error.to_string()),
        Ok(Ok(None)) => Err("it ended without a hello".to_string()),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!("no hello in {} s", PROBE_WAIT.as_secs())),
    };
    // its input closed: it ends by itself; killed when it has not in a moment
    let until = std::time::Instant::now() + Duration::from_secs(3);
    while child.try_exit().is_none() && std::time::Instant::now() < until {
        std::thread::sleep(Duration::from_millis(20));
    }
    child.kill();
    hello
}

/// The helper built in this workspace, for tests and a development run: `MOQUI_ML_HELPER` when set, else
/// `moqui-ml-helper` in the directory of the running executable or one of the four above it (a test's executable is
/// under `target/<profile>/deps` or `target/<profile>/build/<crate>/<hash>/out`; the helper is `target/<profile>`'s,
/// after `cargo build -p moqui-ml-helper`). `None` when it is not there.
pub fn built_helper() -> Option<PathBuf> {
    if let Some(path) = std::env::var_os("MOQUI_ML_HELPER").filter(|path| !path.is_empty()) {
        return Some(PathBuf::from(path));
    }
    let exe = std::env::current_exe().ok()?;
    let file = format!("{CPU_HELPER}{}", std::env::consts::EXE_SUFFIX);
    exe.ancestors()
        .skip(1)
        .take(5)
        .map(|dir| dir.join(&file))
        .find(|path| path.is_file())
}

#[cfg(test)]
#[path = "choose_tests.rs"]
mod tests;
