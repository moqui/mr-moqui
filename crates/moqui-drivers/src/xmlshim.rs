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

//! theseus 18.6.0 links `postgres` against `libxml2.so.2`; a newer host ships only `libxml2.so.16`. There
//! [`crate::embedded`] writes a forwarding `libxml2.so.2` into the install's `lib` before any server binary runs: the
//! build linked it (`build/xmlshim.rs`) and the binary carries it, so the host needs no C compiler. Every theseus
//! binary searches that directory through its `$ORIGIN/../lib` runpath, so the process environment is never changed:
//! `set_var` with other threads running is undefined behaviour.

use std::path::Path;
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
use std::path::PathBuf;

use moqui_lib::error::Error;

/// Whether theseus needs the shim: the host has `libxml2.so.16` and no `libxml2.so.2`.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn needed() -> bool {
    let cache = ldconfig_cache();
    !cache.lines().any(|line| ldconfig_soname(line) == "libxml2.so.2") && libxml2_16_path(&cache).is_some()
}

/// The shim is only built on x86-64 Linux.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn needed() -> bool {
    false
}

/// Write the forwarding library into `lib_dir`, unless the one there is already this build's. A library an older
/// build left (one gcc linked at start) is replaced.
///
/// # Errors
///
/// Returns an error when the shim cannot be written.
#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
pub fn provide(lib_dir: &Path) -> Result<(), Error> {
    // Two clusters sharing one install may start at once. The library is written aside and renamed into
    // place, so a postmaster never maps a half-written file.
    static INSTALL_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = moqui_lib::sync::lock(&INSTALL_LOCK);
    let shared = lib_dir.join("libxml2.so.2");
    let bytes = include_bytes!(concat!(env!("OUT_DIR"), "/libxml2.so.2"));
    if std::fs::read(&shared).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    let staged = lib_dir.join(format!(".xmlshim-{}.tmp", std::process::id()));
    let installed = std::fs::write(&staged, bytes).and_then(|()| std::fs::rename(&staged, &shared));
    if installed.is_err() {
        let _ = std::fs::remove_file(&staged);
    }
    installed.map_err(|err| Error::new("could not install the libxml2 shim").with_source(err))
}

/// The shim is only built on x86-64 Linux.
///
/// # Errors
///
/// Never.
#[cfg(not(all(target_os = "linux", target_arch = "x86_64")))]
pub fn provide(_lib_dir: &Path) -> Result<(), Error> {
    Ok(())
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn ldconfig_cache() -> String {
    std::process::Command::new("ldconfig")
        .arg("-p")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default()
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn ldconfig_soname(line: &str) -> &str {
    line.split_whitespace().next().unwrap_or("")
}

#[cfg(all(target_os = "linux", target_arch = "x86_64"))]
fn libxml2_16_path(cache: &str) -> Option<PathBuf> {
    for line in cache.lines() {
        if ldconfig_soname(line) == "libxml2.so.16" && line.contains("x86-64") {
            let path = PathBuf::from(line.split("=>").nth(1)?.trim());
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}
