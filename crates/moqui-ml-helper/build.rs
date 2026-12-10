//! The source revision the helper is built from, for its hello (`moqui_ml_helper::REVISION`): found as moqui-core's
//! build script finds the server's (`MOQUI_BUILD_REVISION`, else `git rev-parse HEAD`, else `unknown`), so a helper and
//! a server built from one commit say the same, and built again when the checkout's HEAD moves.

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-env-changed=MOQUI_BUILD_REVISION");
    let revision = std::env::var("MOQUI_BUILD_REVISION")
        .ok()
        .filter(|value| !value.is_empty())
        .or_else(|| git(&["rev-parse", "HEAD"]))
        .unwrap_or_else(|| "unknown".into());
    println!("cargo:rustc-env=MOQUI_ML_HELPER_REVISION={}", revision.trim());
    for path in ["HEAD", "refs"] {
        if let Some(found) = git(&["rev-parse", "--git-path", path]) {
            println!("cargo:rerun-if-changed={}", found.trim());
        }
    }
}

/// What `git args` prints, when it succeeds.
fn git(args: &[&str]) -> Option<String> {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
}
