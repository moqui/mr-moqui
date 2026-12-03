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

//! Finding and starting Chromium, for the PDF engine ([`crate::pdf`]) and the browser of `moqui test-client`
//! (`test_client/browser.rs`): the places a binary may be, the launch arguments both use, and the DevTools address the
//! browser writes once it listens. Not vendored: `./moq chromium-download` puts one in `runtime/chromium`, and a binary
//! built with `embed-chromium` carries one, unpacked into the install directory when nothing configured or downloaded
//! comes first (`crate::embedded_programs`). The DevTools client and the process the PDF engine and the presenter's
//! browser worker drive are [`cdp`] and [`process`].

#[cfg(feature = "pdf")]
pub(crate) mod cdp;
#[cfg(feature = "pdf")]
pub(crate) mod process;

use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use moqui_lib::error::Error;

/// The conf attribute that names the Chromium for PDF and the browser tests, by its selector (in messages).
pub const CHROMIUM_PATH: &str = "screen-facade/pdf@chromium-path";

/// [`CHROMIUM_PATH`] by its environment name, which a test server it starts is given.
pub const CHROMIUM_PATH_ENV: &str = "moqui_conf__screen_facade__pdf__chromium_path";

/// The browser [`CHROMIUM_PATH`] names, or empty.
#[must_use]
pub fn configured_chromium() -> String {
    moqui_core::context::conf_env::setting(CHROMIUM_PATH)
}

/// A Chromium or Chrome binary found, and where it was found.
struct Found {
    place: String,
    path: PathBuf,
}

/// The names looked for on the `PATH`, Chromium first, then Google Chrome and Microsoft Edge.
const PATH_NAMES: [&str; 6] = [
    "chromium",
    "chromium-browser",
    "google-chrome",
    "google-chrome-stable",
    "microsoft-edge",
    "microsoft-edge-stable",
];

/// The places a package or installer puts the browser on this OS, Chromium first, then Google Chrome and Microsoft
/// Edge: the distro and snap paths on Linux (which a service's short `PATH` may not reach), `/Applications` and
/// `~/Applications` on macOS, and Program Files and the per-user `LOCALAPPDATA` on Windows.
fn common_locations() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        let apps = [
            "Chromium.app/Contents/MacOS/Chromium",
            "Google Chrome.app/Contents/MacOS/Google Chrome",
            "Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
        ];
        let mut dirs = vec![PathBuf::from("/Applications")];
        if let Some(home) = std::env::var_os("HOME") {
            dirs.push(PathBuf::from(home).join("Applications"));
        }
        apps.iter()
            .flat_map(|app| dirs.iter().map(move |dir| dir.join(app)))
            .collect()
    } else if cfg!(windows) {
        let apps = [
            r"Chromium\Application\chrome.exe",
            r"Google\Chrome\Application\chrome.exe",
            r"Microsoft\Edge\Application\msedge.exe",
        ];
        let dirs: Vec<PathBuf> = ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"]
            .iter()
            .filter_map(|name| std::env::var_os(name).map(PathBuf::from))
            .collect();
        apps.iter()
            .flat_map(|app| dirs.iter().map(move |dir| dir.join(app)))
            .collect()
    } else {
        [
            "/usr/bin/chromium",
            "/usr/bin/chromium-browser",
            "/snap/bin/chromium",
            "/usr/lib/chromium/chromium",
            "/usr/lib64/chromium-browser/chromium-browser",
            "/usr/local/bin/chromium",
            "/usr/bin/google-chrome",
            "/usr/bin/google-chrome-stable",
            "/opt/google/chrome/chrome",
            "/usr/bin/microsoft-edge",
            "/opt/microsoft/msedge/msedge",
        ]
        .iter()
        .map(PathBuf::from)
        .collect()
    }
}

/// Every Chromium and Chrome there is, in order: `configured` when it names a file (`configured_name` says where it
/// came from, for the warning when it does not), the one of [`downloaded_chromium`], the one built into the binary
/// when neither is there (unpacked then, [`embedded_chromium`]), then [`PATH_NAMES`] on the
/// `PATH` and the [`common_locations`] of this OS, Chromium before Google Chrome and Microsoft Edge. One binary under
/// several names (chromium-browser a link to chromium, /usr/bin/google-chrome to /opt/google/chrome) is there once.
fn found_binaries(runtime_dir: Option<&Path>, configured: &str, configured_name: &str, what: &str) -> Vec<Found> {
    let mut found = Vec::new();
    if !configured.is_empty() {
        let path = PathBuf::from(configured);
        if path.is_file() {
            found.push(Found {
                place: configured_name.to_string(),
                path,
            });
        } else {
            tracing::warn!("Chromium for {what}: {configured_name} names {configured}, which is not a file");
        }
    }
    if let Some(runtime_dir) = runtime_dir {
        if let Some(path) = downloaded_chromium(runtime_dir) {
            let place = match std::fs::read_to_string(runtime_dir.join("chromium/REVISION")) {
                Ok(text) => format!(
                    "runtime/chromium (snapshot {})",
                    text.split_whitespace().next().unwrap_or("?")
                ),
                Err(_) => "runtime/chromium".to_string(),
            };
            found.push(Found { place, path });
        }
        if found.is_empty() {
            if let Some((revision, path)) = embedded_chromium(runtime_dir) {
                found.push(Found {
                    place: format!("{EMBEDDED_PLACE} (snapshot {revision})"),
                    path,
                });
            }
        }
    }
    let search = std::env::var_os("PATH").unwrap_or_default();
    let mut installed = Vec::new();
    for name in PATH_NAMES {
        let file = format!("{name}{}", std::env::consts::EXE_SUFFIX);
        if let Some(path) = std::env::split_paths(&search)
            .map(|dir| dir.join(&file))
            .find(|path| path.is_file())
        {
            installed.push((is_chromium(&path), format!("{name} on the PATH"), path));
        }
    }
    for path in common_locations() {
        if path.is_file() {
            installed.push((is_chromium(&path), "a common install location".to_string(), path));
        }
    }
    // Chromium before Google Chrome and Edge; a stable sort keeps the PATH before the common locations.
    installed.sort_by_key(|(chromium, _, _)| !chromium);
    found.extend(installed.into_iter().map(|(_, place, path)| Found { place, path }));
    let mut seen = Vec::new();
    found.retain(|one| {
        let real = std::fs::canonicalize(&one.path).unwrap_or_else(|_| one.path.clone());
        let new = !seen.contains(&real);
        seen.push(real);
        new
    });
    found
}

/// How [`found_binaries`] names the Chromium built into the binary.
const EMBEDDED_PLACE: &str = "the Chromium built into this binary";

/// The Chromium built into the binary for the runtime `runtime_dir`, unpacked when it is not yet, with its revision;
/// `None` when the binary has none or it cannot be unpacked (logged).
fn embedded_chromium(runtime_dir: &Path) -> Option<(&'static str, PathBuf)> {
    let program = crate::embedded_programs::Program::Chromium;
    let revision = program.archive()?.version;
    match crate::embedded_programs::unpack(program, runtime_dir) {
        Ok(Some(dir)) => {
            let path = crate::embedded_programs::chromium_binary(&dir);
            path.is_file().then_some((revision, path))
        }
        Ok(None) => None,
        Err(err) => {
            tracing::warn!("Chromium: could not unpack the one built into this binary: {err}");
            None
        }
    }
}

/// Whether a Chromium was found where a snapshot build is (downloaded or built in), which has no AppArmor profile.
fn is_snapshot(place: &str) -> bool {
    place.starts_with("runtime/chromium") || place.starts_with(EMBEDDED_PLACE)
}

/// Whether a binary is Chromium itself rather than Google Chrome or Microsoft Edge, from its path.
fn is_chromium(path: &Path) -> bool {
    let text = path.to_string_lossy().to_ascii_lowercase();
    text.contains("chromium")
}

/// Look at every place a Chromium may be, log each one found, and choose one for PDF: `configured` (the `pdf`
/// `chromium-path`, `screen-facade/pdf@chromium-path`) when it names a file, else the first of [`found_binaries`]: the one of
/// [`downloaded_chromium`], then the one built in, then an installed Chromium, then an installed Google Chrome or
/// Microsoft Edge.
///
/// # Errors
///
/// Returns the reason PDF is not available, already logged, when no Chromium is chosen.
pub fn find_chromium(runtime_dir: &Path, configured: &str) -> Result<PathBuf, String> {
    let configured = configured.trim();
    let found = found_binaries(Some(runtime_dir), configured, CHROMIUM_PATH, "PDF");
    for one in &found {
        tracing::info!("Chromium for PDF: found {} at {}", one.place, one.path.display());
    }
    if let Some(chosen) = found.first() {
        tracing::info!(
            "Chromium for PDF: using {} from {}",
            chosen.path.display(),
            chosen.place
        );
        if is_snapshot(&chosen.place) {
            check_apparmor_profile(&chosen.path);
        }
        return Ok(chosen.path.clone());
    }
    let reason = if configured.is_empty() {
        moqui_core::screen::PDF_UNAVAILABLE.to_string()
    } else {
        format!("PDF is not available: {CHROMIUM_PATH} names {configured}, which is not a file, and no other Chromium was found")
    };
    tracing::warn!("Chromium for PDF: {reason}");
    Err(reason)
}

/// The browser of the presenter's worker (plans/archive/Assist-Presenter.md §2.2): `configured` (`--chromium`) when it
/// names a file, else an installed Chromium, Google Chrome or Microsoft Edge (a worker has no runtime directory).
/// Logged as the worker's.
///
/// # Errors
///
/// Returns why there is none.
pub fn find_worker_browser(configured: &str) -> Result<PathBuf, String> {
    let configured = configured.trim();
    if !configured.is_empty() && !Path::new(configured).is_file() {
        return Err(format!("--chromium names {configured}, which is not a file"));
    }
    let found = found_binaries(None, configured, "--chromium", "the browser worker");
    match found.first() {
        Some(one) => {
            tracing::info!(
                "Chromium for the browser worker: using {} from {}",
                one.path.display(),
                one.place
            );
            if is_snapshot(&one.place) {
                check_apparmor_profile(&one.path);
            }
            Ok(one.path.clone())
        }
        None => Err("no Chromium: pass --chromium, or install Chromium, Google Chrome or Microsoft Edge".to_string()),
    }
}

/// The browser of `moqui test-client`: `configured` (`--chromium`) when it names a file, else `screen-facade/pdf@chromium-path`
/// when that does, else the first of [`found_binaries`], as for PDF.
///
/// # Errors
///
/// Returns why there is none, naming the places looked at.
pub fn find_test_browser(runtime_dir: Option<&Path>, configured: &str) -> Result<PathBuf, String> {
    let mut configured = configured.trim().to_string();
    let mut name = "--chromium";
    if configured.is_empty() {
        configured = configured_chromium();
        name = CHROMIUM_PATH;
    }
    if !configured.is_empty() && !Path::new(&configured).is_file() {
        return Err(format!("{name} names {configured}, which is not a file"));
    }
    let found = found_binaries(runtime_dir, &configured, name, "the browser tests");
    match found.first() {
        Some(one) => {
            tracing::debug!(
                "Chromium for the browser tests: {} from {}",
                one.path.display(),
                one.place
            );
            if is_snapshot(&one.place) {
                check_apparmor_profile(&one.path);
            }
            Ok(one.path.clone())
        }
        None => Err(format!(
            "no Chromium: pass --chromium or set {CHROMIUM_PATH}, run ./moq chromium-download, or install Chromium, \
             Google Chrome or Microsoft Edge"
        )),
    }
}

/// The Chromium that `./moq chromium-download` put in `runtime/chromium`.
#[must_use]
pub fn downloaded_chromium(runtime_dir: &Path) -> Option<PathBuf> {
    ["chrome", "Chromium.app/Contents/MacOS/Chromium"]
        .iter()
        .map(|name| runtime_dir.join("chromium").join(name))
        .find(|candidate| candidate.is_file())
}

/// Whether AppArmor limits unprivileged user namespaces (Ubuntu 23.10 and later), which keeps a Chromium that has no
/// AppArmor profile from starting its sandbox.
#[must_use]
pub fn userns_restricted() -> bool {
    std::fs::read_to_string("/proc/sys/kernel/apparmor_restrict_unprivileged_userns")
        .is_ok_and(|text| text.trim() == "1")
}

/// Warn when the downloaded Chromium needs the `moqui-chromium` AppArmor profile that `./moq chromium-download`
/// describes and it is not there. Distro and Chrome packages install their own profiles.
fn check_apparmor_profile(binary: &Path) {
    if !userns_restricted() {
        return;
    }
    let real = std::fs::canonicalize(binary).unwrap_or_else(|_| binary.to_path_buf());
    let named = std::fs::read_to_string("/etc/apparmor.d/moqui-chromium")
        .is_ok_and(|text| text.contains(&format!("\"{}\"", real.display())));
    if !named {
        tracing::warn!(
            "Chromium: AppArmor limits unprivileged user namespaces here and no moqui-chromium profile names {}, \
             so it cannot start its sandbox and PDF and the browser tests will fail; ./moq help chromium-download shows \
             how to add one",
            real.display()
        );
    }
}

/// The browser's arguments, apart from the profile, the window and how DevTools is reached: headless, and nothing that
/// phones home. The sandbox stays on. The PDF engine adds its proxy arguments, which keep a document off the network,
/// and DevTools over a pipe ([`PIPE_ARGS`]); the test client DevTools on a loopback port ([`PORT_ARGS`]).
#[must_use]
pub fn launch_args() -> [&'static str; 11] {
    [
        "--headless=new",
        "--no-first-run",
        "--no-default-browser-check",
        "--disable-gpu",
        "--disable-extensions",
        "--disable-background-networking",
        "--disable-component-update",
        "--disable-sync",
        "--metrics-recording-only",
        "--password-store=basic",
        "--use-mock-keychain",
    ]
}

/// DevTools on the browser's file descriptors 3 (commands in) and 4 (answers out), each message JSON ending in a NUL:
/// no socket, so no other process of the machine reaches the pages, which hold the documents being printed
/// (SEC-SCR-10).
pub const PIPE_ARGS: [&str; 1] = ["--remote-debugging-pipe"];

/// DevTools on an ephemeral loopback port, for the test client's browser, whose address it reads from
/// `DevToolsActivePort` ([`devtools_url`]): any local process may connect to it, so it is a development tool's.
pub const PORT_ARGS: [&str; 2] = ["--remote-debugging-address=127.0.0.1", "--remote-debugging-port=0"];

/// The browser socket from `DevToolsActivePort` in the profile, which Chromium writes once it listens.
///
/// # Errors
///
/// Returns an error when the browser exits first or does not listen within `wait`.
pub fn devtools_url(profile: &Path, child: &mut Child, wait: Duration) -> Result<String, Error> {
    let file = profile.join("DevToolsActivePort");
    let deadline = Instant::now() + wait;
    loop {
        if let Ok(text) = std::fs::read_to_string(&file) {
            let mut lines = text.lines();
            if let (Some(port), Some(path)) = (lines.next(), lines.next()) {
                return Ok(format!("ws://127.0.0.1:{}{}", port.trim(), path.trim()));
            }
        }
        if let Ok(Some(status)) = child.try_wait() {
            return Err(Error::new(format!("Chromium exited before it listened: {status}")));
        }
        if Instant::now() >= deadline {
            return Err(Error::new(format!("Chromium did not write {}", file.display())));
        }
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// SEC-SCR-10: the shared arguments open no DevTools port; the PDF engine adds the pipe and only the test client a
    /// port.
    #[test]
    fn devtools_is_a_pipe_unless_a_port_is_asked_for() {
        assert!(!launch_args().iter().any(|arg| arg.starts_with("--remote-debugging")));
        assert_eq!(PIPE_ARGS, ["--remote-debugging-pipe"]);
        assert!(PORT_ARGS.iter().any(|arg| arg.starts_with("--remote-debugging-port")));
    }

    #[test]
    fn a_configured_browser_that_is_no_file_is_an_error_and_one_that_is_comes_first() {
        let err = find_test_browser(None, "/nowhere/chromium").unwrap_err();
        assert!(err.contains("names /nowhere/chromium, which is not a file"), "{err}");
        let dir = std::env::temp_dir().join(format!("moqui-chromium-find-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("my-chromium");
        std::fs::write(&fake, "").unwrap();
        assert_eq!(find_test_browser(Some(&dir), fake.to_str().unwrap()).unwrap(), fake);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
