//! The source revision the helper is built from, for its hello (`moqui_ml_helper::REVISION`): found as moqui-core's
//! build script finds the server's (`MOQUI_BUILD_REVISION`, else `git rev-parse HEAD`, else `unknown`), so a helper and
//! a server built from one commit say the same, and built again when the checkout's HEAD moves.
//!
//! And the framework's model scripts and catalog (`runtime/components/base/framework/ml`), listed for the standalone
//! helper to carry in its binary (`src/standalone/scripts.rs`, plans/Candle-Vulkan.md §6 RH3): each `.js`, `.json` and
//! `.txt` file there, by its path relative to it, in `$OUT_DIR/framework_ml.rs`.

use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    embed_framework_ml();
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

/// Writes `$OUT_DIR/framework_ml.rs`: `FRAMEWORK_ML`, each file of the framework's `ml/` directory as its relative path
/// and its bytes (`include_bytes!`), sorted by path.
fn embed_framework_ml() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").expect("cargo sets CARGO_MANIFEST_DIR"));
    let ml = manifest.join("../../runtime/components/base/framework/ml");
    let ml = ml
        .canonicalize()
        .unwrap_or_else(|error| panic!("the framework's model scripts {} are not there: {error}", ml.display()));
    println!("cargo:rerun-if-changed={}", ml.display());
    let mut files = Vec::new();
    gather(&ml, Path::new(""), &mut files);
    files.sort();
    let mut out = String::from(
        "/// The framework's model scripts and catalog (runtime/components/base/framework/ml), each by its path relative \
         to it (build.rs).\npub(crate) const FRAMEWORK_ML: &[(&str, &[u8])] = &[\n",
    );
    for (relative, path) in &files {
        println!("cargo:rerun-if-changed={}", path.display());
        out.push_str(&format!(
            "    ({:?}, include_bytes!({:?})),\n",
            relative,
            path.display().to_string()
        ));
    }
    out.push_str("];\n");
    let target = PathBuf::from(std::env::var("OUT_DIR").expect("cargo sets OUT_DIR")).join("framework_ml.rs");
    std::fs::write(&target, out).unwrap_or_else(|error| panic!("{} was not written: {error}", target.display()));
}

/// The scripts and their data (`.js`, `.json`, `.txt`) under `dir`, each as its path relative to the top (with `/`)
/// and its path on disk.
fn gather(dir: &Path, relative: &Path, files: &mut Vec<(String, PathBuf)>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|error| panic!("{} did not read: {error}", dir.display()));
    for entry in entries {
        let entry = entry.unwrap_or_else(|error| panic!("{} did not read: {error}", dir.display()));
        let path = entry.path();
        let name = relative.join(entry.file_name());
        if path.is_dir() {
            gather(&path, &name, files);
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| matches!(ext, "js" | "json" | "txt"))
        {
            let parts: Vec<String> = name
                .components()
                .map(|part| part.as_os_str().to_string_lossy().to_string())
                .collect();
            files.push((parts.join("/"), path));
        }
    }
}
