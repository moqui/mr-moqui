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

//! The splash page (`splash/index.html`) as a URL the window goes to: while the node starts, and with the error when
//! it fails, before or after it started. The message is in the URL, so the page has it when it loads rather than
//! from a script run on a page that may not have loaded yet. While the node's seal waits on the person
//! (`crate::node::unlock`) the page shows its prompt, which it reads by a command, so no secret is in a URL.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;

use moqui_host::parent_seal::Answer;
use serde_json::Value;
use tauri::{AppHandle, Manager, Url};

use crate::node::unlock::{Shown, Unlock};

/// The app's own pages in a bundle: under CEF they are on `http://tauri.localhost` (`tauri_runtime_cef`'s
/// `custom_scheme_url`).
const BUNDLED: &str = "http://tauri.localhost/";
/// The page of the splash, under [`base`].
const PAGE: &str = "index.html";

/// Where the app's own pages are in this run, set once by [`init`].
static BASE: OnceLock<Url> = OnceLock::new();

/// Whether the node is starting on a new runtime, which makes its database first: the page says so, as that takes much
/// longer than a start.
static FIRST_START: AtomicBool = AtomicBool::new(false);

/// Whether a node never started on `runtime`: it keeps its instance's id there from its first start.
pub(crate) fn first_start_of(runtime: &Path) -> bool {
    !runtime.join("db").join("instance_id").exists()
}

/// Have the page say that the database is being set up (`first`), or only that the node is starting.
pub(crate) fn set_first_start(first: bool) {
    FIRST_START.store(first, Ordering::Relaxed);
}

/// Keep where the app's own pages are, before the window opens on them: `dev_url` in a development run, as Tauri
/// resolves `WebviewUrl::App` (`cargo tauri dev` serves `frontendDist` on a loopback port of its own when there is no
/// `devUrl`, and sets it), else the bundle's.
pub(crate) fn init(dev_url: Option<&Url>) {
    let _ = BASE.set(base_for(dev_url));
}

/// The app's pages' base for `dev_url`, as [`init`] keeps it.
pub(crate) fn base_for(dev_url: Option<&Url>) -> Url {
    dev_url
        .cloned()
        .unwrap_or_else(|| Url::parse(BUNDLED).expect("the bundle's URL is a URL"))
}

/// Where the app's own pages are in this run.
pub(crate) fn base() -> Url {
    BASE.get().cloned().unwrap_or_else(|| base_for(None))
}

/// The page the window opens on, under [`base`].
pub(crate) fn page() -> &'static str {
    if FIRST_START.load(Ordering::Relaxed) {
        "index.html?first=1"
    } else {
        PAGE
    }
}

/// The splash page, with `failed` as the error it shows; without, it says the node is starting.
pub(crate) fn url(failed: Option<&str>) -> Url {
    url_on(&base(), failed, FIRST_START.load(Ordering::Relaxed))
}

/// [`url`] with the app's pages at `base`, on a `first` start or another.
pub(crate) fn url_on(base: &Url, failed: Option<&str>, first: bool) -> Url {
    let mut url = base.join(PAGE).unwrap_or_else(|_| base.clone());
    if let Some(message) = failed {
        url.query_pairs_mut().append_pair("failed", message);
    } else if first {
        url.query_pairs_mut().append_pair("first", "1");
    }
    url
}

/// The splash page with the node's seal prompt ([`node_unlock_shown`] says what it is).
pub(crate) fn unlock_url() -> Url {
    let mut url = url(None);
    url.query_pairs_mut().append_pair("unlock", "1");
    url
}

/// Whether the caller is the splash page: only it has the seal's commands (`capabilities/splash.json`), which Tauri
/// also grants the pages of the app's schemes.
fn from_splash(webview: &tauri::Webview) -> Result<(), String> {
    if webview.url().is_ok_and(|url| is_splash(&url, &base())) {
        Ok(())
    } else {
        Err("Only the splash page answers the node's seal".to_string())
    }
}

/// What the splash page shows for the node's seal, or null when the node does not wait on the person.
#[tauri::command]
pub(crate) async fn node_unlock_shown(app: AppHandle, webview: tauri::Webview) -> Result<Value, String> {
    from_splash(&webview)?;
    let shown = app.state::<Unlock>().current().and_then(|prompts| prompts.shown());
    Ok(shown.map_or(Value::Null, |shown| shown.to_json()))
}

/// The person's answer to the node's seal: `{"answer": "passphrase", "passphrase": ...}`, `{"answer": "shares",
/// "shares": [...]}`, `{"answer": "saved"}` or `{"answer": "cancel"}`.
#[tauri::command]
pub(crate) async fn node_unlock_answer(app: AppHandle, webview: tauri::Webview, answer: Value) -> Result<(), String> {
    from_splash(&webview)?;
    let text = |name: &str| answer.get(name).and_then(Value::as_str).map(str::to_string);
    let answer = match answer.get("answer").and_then(Value::as_str) {
        Some("passphrase") => Answer::Passphrase(text("passphrase").ok_or("no passphrase")?),
        Some("shares") => Answer::Shares(
            text("shares")
                .ok_or("no shares")?
                .lines()
                .map(str::trim)
                .filter(|line| !line.is_empty())
                .map(str::to_string)
                .collect(),
        ),
        Some("saved") => Answer::Saved,
        Some("cancel") => Answer::Cancel,
        _ => return Err("not an answer".to_string()),
    };
    let prompts = app
        .state::<Unlock>()
        .current()
        .ok_or("the node is not waiting for an answer")?;
    prompts.answer(answer)
}

/// Save the recovery shares shown to a file the person picks, readable by them only. Whether one was written.
#[tauri::command]
pub(crate) async fn node_unlock_save(app: AppHandle, webview: tauri::Webview) -> Result<bool, String> {
    from_splash(&webview)?;
    let shown = app.state::<Unlock>().current().and_then(|prompts| prompts.shown());
    let Some(Shown::Recovery { shares, threshold, .. }) = shown.as_ref() else {
        return Err("no recovery shares are shown".to_string());
    };
    let text = zeroize::Zeroizing::new(format!(
        "MR Moqui: the recovery shares of this computer's node\n\nAny {threshold} of them open the node when the OS \
         wallet no longer holds its passphrase (another computer, a wallet reset). Keep them apart from the computer, \
         and from each other.\n\n{}\n",
        shares.join("\n")
    ));
    let documents = app.path().document_dir().ok().filter(|path| path.is_dir());
    let (sent, chosen) = std::sync::mpsc::channel();
    crate::backup::pick(
        &app,
        move || {
            let mut dialog = rfd::AsyncFileDialog::new()
                .set_title("Save the recovery shares")
                .set_file_name("MR-Moqui-recovery-shares.txt");
            if let Some(documents) = documents {
                dialog = dialog.set_directory(documents);
            }
            dialog.save_file()
        },
        move |file| {
            let _ = sent.send(file.map(|file| file.path().to_path_buf()));
        },
    );
    let chosen = tauri::async_runtime::spawn_blocking(move || chosen.recv().ok().flatten())
        .await
        .map_err(|err| err.to_string())?;
    let Some(path) = chosen else {
        return Ok(false);
    };
    write_private(&path, &text)?;
    Ok(true)
}

/// Write `text` to a new file at `path` that only this user reads.
fn write_private(path: &std::path::Path, text: &str) -> Result<(), String> {
    use std::io::Write as _;
    let mut file = moqui_lib::private_fs::file_options()
        .write(true)
        .create(true)
        .truncate(true)
        .open(path)
        .map_err(|err| format!("{}: {err}", path.display()))?;
    moqui_lib::private_fs::restrict(path).map_err(|err| format!("{}: {err}", path.display()))?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|err| format!("{}: {err}", path.display()))
}

/// The splash page's Restart button: the tray's Restart node. Only the app's own pages may call it
/// (`capabilities/splash.json`); the node's origin has the bridge's commands and not this one. Tauri counts the pages
/// of the app's schemes as local too (the node in process, a client's shell), so the page is checked to be the splash.
#[tauri::command]
pub(crate) fn restart_node(app: AppHandle, webview: tauri::Webview) -> Result<(), String> {
    let on_splash = webview.url().is_ok_and(|url| is_splash(&url, &base()));
    if !on_splash {
        return Err("Only the splash page restarts the node".to_string());
    }
    crate::restart(&app);
    Ok(())
}

/// Whether `url` is one of the app's own pages at `base` (or the bundle's), where the splash page is.
pub(crate) fn is_splash(url: &Url, base: &Url) -> bool {
    url.origin() == base.origin() || url.host_str() == Some("tauri.localhost")
}

#[cfg(test)]
#[path = "splash_tests.rs"]
mod tests;
