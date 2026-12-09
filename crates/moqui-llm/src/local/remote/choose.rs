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

//! Which helper program runs the engine (`ml@helper`, plans/ML-Helper.md §2.1): `auto` takes a GPU helper that is
//! installed and whose hello reports a working GPU of its kind on `ml@engine`'s tensor engine, CUDA first, then (for
//! Burn) Vulkan, else the CPU helper. The Vulkan helper is Burn's, so with candle it is not tried: its GPU would go
//! unused. Any other value is a program's name or path: a name (`moqui-ml-helper-cuda`) is looked for as `auto`'s are,
//! beside the server's own executable first, then on the `PATH` (moqui-helper's lookup); a path is used as it is. A GPU
//! helper is tried by [`probe`]: started, its hello read and agreed, its input closed.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::mpsc;
use std::time::Duration;

use moqui_helper::lookup::helper_command;
use moqui_helper::process::{CommandSpawn, Spawn};
use moqui_ml_proto::frame::read_frame;
use moqui_ml_proto::message::{read_hello, Hello};
use moqui_ml_proto::types::{DeviceKind, TensorEngine};

/// The CPU helper (Metal and Accelerate on macOS).
pub const CPU_HELPER: &str = "moqui-ml-helper";
/// candle's CUDA build of the helper.
pub const CUDA_HELPER: &str = "moqui-ml-helper-cuda";
/// Burn's Vulkan build of the helper.
pub const VULKAN_HELPER: &str = "moqui-ml-helper-vulkan";

/// How long a probed helper has to say hello.
const PROBE_WAIT: Duration = Duration::from_secs(60);

/// The program chosen, and its hello when it was probed.
#[derive(Clone, Debug)]
pub struct Chosen {
    pub program: String,
    pub hello: Option<Hello>,
}

/// The program `ml@helper`'s value `helper` names for sessions on `engine` (`ml@engine`; see the module notes).
pub fn choose(helper: &str, engine: TensorEngine) -> Chosen {
    let helper = helper.trim();
    if !(helper.is_empty() || helper.eq_ignore_ascii_case("auto")) {
        let exe = std::env::current_exe().ok();
        let program = named(helper, exe.as_deref());
        tracing::info!("ml@helper: {program}");
        return Chosen { program, hello: None };
    }
    for &(name, wanted) in candidates(engine) {
        let program = helper_command("", name);
        if !installed(&program) {
            continue;
        }
        match probe(&program) {
            Ok(hello) if hello.engine.known() != Some(engine) => tracing::info!(
                "ml@helper auto: {program} computes on {}, and ml@engine is {engine}; passed over",
                hello.engine.as_str()
            ),
            Ok(hello) if has_gpu(&hello, wanted) => {
                tracing::info!("ml@helper auto: {program}, whose GPU works on {engine}");
                return Chosen {
                    program,
                    hello: Some(hello),
                };
            }
            Ok(_) => tracing::info!("ml@helper auto: {program} found no working GPU of its kind; passed over"),
            Err(why) => tracing::warn!("ml@helper auto: {program} did not say hello ({why}); passed over"),
        }
    }
    let program = helper_command("", CPU_HELPER);
    tracing::info!("ml@helper auto: {program}, on the CPU (ml@engine {engine})");
    Chosen { program, hello: None }
}

/// The GPU helpers `auto` tries for `engine`, in order, with the device each must report: the Vulkan build is Burn's;
/// the CUDA build's engine is its hello's (candle's, or a Burn CUDA build's), checked when it is probed.
fn candidates(engine: TensorEngine) -> &'static [(&'static str, DeviceKind)] {
    match engine {
        TensorEngine::Candle => &[(CUDA_HELPER, DeviceKind::Cuda(0))],
        TensorEngine::Burn => &[
            (CUDA_HELPER, DeviceKind::Cuda(0)),
            (VULKAN_HELPER, DeviceKind::Vulkan(0)),
        ],
    }
}

/// A program `ml@helper` names, for the server's executable `exe`: a name beside it when it is there, else on the
/// `PATH`; a path as it is.
fn named(helper: &str, exe: Option<&Path>) -> String {
    if Path::new(helper).components().count() > 1 {
        return helper.to_string();
    }
    moqui_helper::lookup::helper_program("", helper, exe)
}

/// Whether `hello` reports a GPU of `wanted`'s kind.
fn has_gpu(hello: &Hello, wanted: DeviceKind) -> bool {
    hello
        .devices
        .iter()
        .filter_map(|device| device.kind.known())
        .any(|kind| {
            matches!(
                (kind, wanted),
                (DeviceKind::Cuda(_), DeviceKind::Cuda(_)) | (DeviceKind::Vulkan(_), DeviceKind::Vulkan(_))
            )
        })
}

/// Whether `program` (a path, or a name on the `PATH`) is there to run.
fn installed(program: &str) -> bool {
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
