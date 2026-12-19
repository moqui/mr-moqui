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

//! The source revision a build script names: build.rs of this crate (the server's) and of moqui-ml-helper (the helper's)
//! both include this file, so a helper and a server built from one commit say the same.

use std::path::PathBuf;
use std::process::Command;

/// `MOQUI_BUILD_REVISION`, else the commit checked out, else `unknown` (a source archive without git metadata). Cargo is
/// told to run the build script again when it moves.
pub fn revision() -> String {
    println!("cargo:rerun-if-env-changed=MOQUI_BUILD_REVISION");
    if let Some(given) = std::env::var("MOQUI_BUILD_REVISION")
        .ok()
        .map(|value| value.trim().to_string())
        .filter(|value| !value.is_empty())
    {
        return given;
    }
    watch("HEAD");
    if let Some(branch) = git(&["symbolic-ref", "-q", "HEAD"]) {
        watch(&branch);
    }
    git(&["rev-parse", "HEAD"]).unwrap_or_else(|| "unknown".into())
}

/// Watch the file git keeps `name` in: `HEAD`, which a checkout writes, and the branch checked out, which a commit
/// does. Not the whole of `refs`, which each fetch writes. A branch that is only in `packed-refs` has no file until
/// its next commit: the nearest directory that is there is watched for it, since cargo takes a path that is not there
/// as always changed.
fn watch(name: &str) {
    let Some(mut path) = git(&["rev-parse", "--git-path", name]).map(PathBuf::from) else {
        return;
    };
    while !path.exists() {
        if !path.pop() || path.as_os_str().is_empty() {
            return;
        }
    }
    println!("cargo:rerun-if-changed={}", path.display());
}

/// What `git args` prints, when it succeeds.
fn git(args: &[&str]) -> Option<String> {
    Command::new("git")
        .args(args)
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|text| text.trim().to_string())
        .filter(|text| !text.is_empty())
}
