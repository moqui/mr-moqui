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

//! Narrow IPC surface for the node and authenticated remote application windows. The webview,
//! credentials, account and local file names all come from the desktop host.

use super::{settings, Format, Native, Request, Spooler, MAX_BYTES};
use crate::client::{Client, APP_ORIGIN};
use crate::node::scheme::Local;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, Url, Webview};

static SERIAL: Mutex<()> = Mutex::new(());
const DENIED: &str = "Sign in to the current account to use desktop printers";
const FAILED: &str = "Unable to retrieve the authorized shipment document";
const TIMEOUT: Duration = Duration::from_secs(60);

fn read(status: u16, reader: impl Read) -> Result<Vec<u8>, String> {
    if status != 200 {
        return Err(FAILED.into());
    }
    let mut bytes = Vec::new();
    reader
        .take(MAX_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| FAILED)?;
    if bytes.len() > MAX_BYTES {
        return Err("Print document too large".into());
    }
    Ok(bytes)
}

#[derive(PartialEq)]
enum Source {
    Remote { base: String, key: String },
    Node { origin: Url, cookie: String },
}

impl Source {
    fn get(&self, app: &AppHandle, path: &str) -> Result<Vec<u8>, String> {
        match self {
            Self::Remote { base, key } => {
                let client = app.try_state::<Client>().ok_or(DENIED)?;
                let request = moqui_client::proxy::Request {
                    method: "GET".into(),
                    path: path.into(),
                    ..Default::default()
                };
                let response = client
                    .core
                    .proxy()
                    .send_within(base, Some(key), APP_ORIGIN, request, Some(TIMEOUT))
                    .map_err(|_| FAILED)?;
                read(response.status, response.into_reader())
            }
            Self::Node { origin, cookie } => {
                if let Some(local) = app.try_state::<Local>() {
                    let node = local.node().ok_or(DENIED)?;
                    let headers = [
                        ("Host".into(), "moqui-node.localhost".into()),
                        ("Cookie".into(), cookie.clone()),
                        ("Sec-Fetch-Site".into(), "same-origin".into()),
                    ];
                    let response = node.request("GET", path, &headers, Vec::new()).map_err(|_| FAILED)?;
                    if response.status != 200 {
                        return Err(FAILED.into());
                    }
                    let bytes = response.bytes().map_err(|_| FAILED)?;
                    if bytes.len() > MAX_BYTES {
                        return Err("Print document too large".into());
                    }
                    return Ok(bytes);
                }
                let http = reqwest::blocking::Client::builder()
                    .no_proxy()
                    .redirect(reqwest::redirect::Policy::none())
                    .timeout(TIMEOUT)
                    .build()
                    .map_err(|_| FAILED)?;
                let response = http
                    .get(origin.join(path).map_err(|_| FAILED)?)
                    .header("Cookie", cookie)
                    .header("Sec-Fetch-Site", "same-origin")
                    .send()
                    .map_err(|_| FAILED)?;
                read(response.status().as_u16(), response)
            }
        }
    }
}

fn permitted(label: &str, origin: &str, node: Option<&str>, remote: Option<(&str, &str)>) -> bool {
    if let Some((page, active)) = remote {
        label.starts_with("remote-") && origin == APP_ORIGIN && page == active
    } else {
        crate::pages::is_node_page(label) && Some(origin) == node
    }
}

#[derive(PartialEq)]
struct Session {
    source: Source,
    scope: String,
    name: String,
}

impl Session {
    fn current(app: &AppHandle, view: &Webview) -> Result<Self, String> {
        let origin = view.url().map_err(|_| DENIED)?.origin().ascii_serialization();
        if let Some(client) = app.try_state::<Client>() {
            let (account, key) = client
                .core
                .account_of(client.host.as_ref(), view.label())
                .ok_or(DENIED)?;
            let (active, active_key) = client.core.current().ok_or(DENIED)?;
            if !permitted(view.label(), &origin, None, Some((&account.id, &active.id))) || key != active_key {
                return Err(DENIED.into());
            }
            let key = key.ok_or(DENIED)?;
            let scope = remote_scope(&account.id);
            return Ok(Self {
                name: format!("{} on {}", account.username, account.server),
                source: Source::Remote {
                    base: account.server,
                    key,
                },
                scope,
            });
        }
        let node = crate::node_origin(app).ok_or(DENIED)?;
        if !permitted(view.label(), &origin, Some(&node.origin().ascii_serialization()), None) {
            return Err(DENIED.into());
        }
        let cookie = if let Some(local) = app.try_state::<Local>() {
            local.jar.header().ok_or(DENIED)?
        } else {
            view.cookies_for_url(node.clone())
                .map_err(|_| DENIED)?
                .into_iter()
                .map(|c| format!("{}={}", c.name(), c.value()))
                .collect::<Vec<_>>()
                .join("; ")
        };
        if cookie.is_empty() {
            return Err(DENIED.into());
        }
        let source = Source::Node { origin: node, cookie };
        let config = source.get(app, "/qapps/clientConfig").map_err(|_| DENIED)?;
        let user = serde_json::from_slice::<Value>(&config).map_err(|_| DENIED)?;
        let id = user["userId"].as_str().filter(|id| !id.is_empty()).ok_or(DENIED)?;
        let state = app.try_state::<crate::NodeState>().ok_or(DENIED)?;
        let started = moqui_lib::sync::lock(&state.started_with);
        let runtime = &started.as_ref().ok_or(DENIED)?.runtime;
        let scope = format!(
            "node-{}",
            moqui_lib::json::canonical_sha256(&json!([runtime.to_string_lossy(), id]))
        );
        Ok(Self {
            source,
            scope,
            name: format!("{} on the local node", user["username"].as_str().unwrap_or(id)),
        })
    }

    fn approve(&self, prompt: &str) -> Result<(), String> {
        let result = rfd::MessageDialog::new()
            .set_title("MR Moqui desktop printing")
            .set_description(format!("{}\n\n{prompt}", self.name))
            .set_buttons(rfd::MessageButtons::OkCancel)
            .show();
        if result == rfd::MessageDialogResult::Ok {
            Ok(())
        } else {
            Err("Printing canceled".into())
        }
    }
}

// A short, self-contained PDF with its own media size. Do not require a real shipment for setup.
fn sample(label: bool) -> Vec<u8> {
    let media = if label { "288 432" } else { "612 792" };
    let text = "BT /F1 15 Tf 24 360 Td (MR Moqui printer test) Tj ET\n";
    let mut pdf = "%PDF-1.4\n".to_string();
    let mut table = "xref\n0 6\n0000000000 65535 f \n".to_string();
    for (index, object) in [
        "<</Type/Catalog/Pages 2 0 R>>".into(),
        "<</Type/Pages/Count 1/Kids[3 0 R]>>".into(),
        format!("<</Type/Page/Parent 2 0 R/MediaBox[0 0 {media}]/Resources<</Font<</F1 4 0 R>>>>/Contents 5 0 R>>"),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>".into(),
        format!("<</Length {}>>\nstream\n{text}endstream", text.len()),
    ]
    .iter()
    .enumerate()
    {
        table.push_str(&format!("{:010} 00000 n \n", pdf.len()));
        pdf.push_str(&format!("{} 0 obj\n{object}\nendobj\n", index + 1));
    }
    format!(
        "{pdf}{table}trailer\n<</Root 1 0 R/Size 6>>\nstartxref\n{}\n%%EOF\n",
        pdf.len()
    )
    .into_bytes()
}

fn remote_scope(id: &str) -> String {
    format!("remote-{}", moqui_lib::json::canonical_sha256(&json!(id)))
}

/// A shared sign-out or a forgotten account drops printer grants with the rest of the profile.
pub(crate) fn forget_removed(app: &AppHandle, kept: &[String]) {
    let _serial = moqui_lib::sync::lock(&SERIAL);
    let Ok(dir) = app.path().app_config_dir() else { return };
    let Ok(files) = std::fs::read_dir(dir.join("printers")) else {
        return;
    };
    let keep = kept.iter().map(|id| remote_scope(id)).collect::<Vec<_>>();
    for file in files.flatten() {
        let path = file.path();
        let Some(name) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with("remote-") && !keep.iter().any(|id| name == id) {
            if let Err(err) = std::fs::remove_file(path) {
                tracing::warn!("Cannot remove old account printer settings: {err}");
            }
        }
    }
}

fn run(app: &AppHandle, view: &Webview, action: &str, data: &Value) -> Result<Value, String> {
    let _serial = moqui_lib::sync::lock(&SERIAL);
    let session = Session::current(app, view)?;
    let check = || {
        if Session::current(app, view)? == session {
            Ok(())
        } else {
            Err(DENIED.to_string())
        }
    };
    let dir = app
        .path()
        .app_config_dir()
        .map_err(|_| "No workstation settings folder")?
        .join("printers");
    let mut state = settings::State::load(&dir, &session.scope)?;
    let queue = |prefs: &Value, role: &str| prefs[role].as_str().unwrap_or("None").to_string();
    match action {
        "settings" => Ok(state.settings()),
        "choices" => Ok(json!({"printers":Native.installed()?, "settings":state.settings()})),
        "destination" => {
            let dest = settings::destination(data)?;
            session.approve(&format!(
                "Remember the purchase destination {}?",
                if dest.is_empty() { "Use account default" } else { dest }
            ))?;
            check()?;
            state.set_destination(data)
        }
        "configure" | "test" => {
            let prefs = settings::selection(data, &Native.installed()?)?;
            if action == "configure" {
                session.approve(&format!("Save these workstation settings?\nMain: {}\nLabel: {}\nZPL II: {}\nAutomatic printing: {}\nPurchase destination: {}",
                    queue(&prefs,"main"),queue(&prefs,"label"), prefs["zpl"],prefs["automatic"],prefs["destination"].as_str().unwrap_or("")))?;
                check()?;
                return state.configure(prefs);
            }
            let role = data["role"]
                .as_str()
                .filter(|r| matches!(*r, "main" | "label"))
                .ok_or("Invalid printer role")?;
            let name = prefs[role].as_str().ok_or("Choose a printer first")?;
            let label = role == "label";
            let (format, bytes) = if label && prefs["zpl"] == true {
                (
                    Format::Zpl,
                    b"^XA^FO40,40^A0N,38,38^FDMR Moqui printer test^FS^XZ".to_vec(),
                )
            } else {
                (Format::Pdf(label.then_some((101.6, 152.4))), sample(label))
            };
            session.approve(&format!("Print a {} test page on {name}?", format.name()))?;
            check()?;
            let job = Native.submit(name, role, &format, 1, &bytes)?;
            Ok(json!({"status":"submitted","jobId":job}))
        }
        "submit" => {
            let request = Request::parse(data)?;
            let prefs = state.settings();
            state.print(
                &Native,
                &request,
                |path| session.source.get(app, path),
                || {
                    if !request.automatic {
                        session.approve(&format!(
                            "Print {} ({} copies) on {}?",
                            request.item,
                            request.copies,
                            queue(&prefs, request.role)
                        ))?;
                    }
                    check()
                },
            )
        }
        _ => Err("Unknown desktop printer action".into()),
    }
}

#[tauri::command]
pub(crate) async fn desktop_print(
    app: AppHandle,
    webview: Webview,
    action: String,
    data: Value,
) -> Result<Value, String> {
    tauri::async_runtime::spawn_blocking(move || run(&app, &webview, &action, &data))
        .await
        .map_err(|_| "Uncertain: Check the print queue before retrying".to_string())?
}

#[cfg(test)]
#[path = "host_tests.rs"]
mod tests;
