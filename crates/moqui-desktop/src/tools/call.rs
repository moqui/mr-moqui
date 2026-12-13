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

//! The call controls (plans/archive/Autofill-Tools.md §3.9): the main window's page tells the host the call it is in
//! (`call_state`: joined, its kind, held, left) and its microphone (`call_status`: muted, push-to-talk, talking, who
//! speaks), as it tells the counts and presence; the host keeps it here. While a call is live and the main window is
//! not in front, a small window of the app's own page (`splash/call.html`) stays on top of the other applications
//! with the call's name, its time, who speaks, the microphone and Leave. The app's global key ([`super::keys`]) mutes
//! and unmutes, or with push-to-talk talks while held. Every action goes to the page as `moqui.call.hostAction`,
//! which does it as the call's own buttons do: the page owns the call and its media, the host only asks.

use std::sync::Mutex;

use serde_json::{json, Value};
use tauri::ipc::CapabilityBuilder;
use tauri::webview::NewWindowResponse;
use tauri::{AppHandle, Manager, PhysicalPosition, Url, Webview, WebviewUrl, WebviewWindowBuilder, WindowEvent};

/// The mini window's window and webview label.
pub(crate) const MINI: &str = "call-mini";

/// The mini window's commands, granted to its webview alone.
pub(crate) const PERMISSIONS: [&str; 2] = ["allow-call-mini-state", "allow-call-mini-act"];

/// The page's commands, granted with the bridge's to the main webview (`bridge.rs` `PERMISSIONS`, `client/windows.rs`
/// `SHELL_PERMISSIONS`, which a test checks against this).
#[cfg(test)]
pub(crate) const PAGE_PERMISSIONS: [&str; 2] = ["allow-call-state", "allow-call-status"];

/// What the host may ask of the page's call: the microphone, Leave, and push-to-talk's key down and up.
pub(crate) const ACTIONS: [&str; 6] = ["mute", "unmute", "toggle", "leave", "talk-down", "talk-up"];

/// The longest name and speaker the page may hand over, in characters.
const NAME_MAX: usize = 200;

/// The call the main window's page is in, as it told the host.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct Live {
    pub(crate) call_session_id: String,
    pub(crate) name: String,
    pub(crate) video: bool,
    pub(crate) held: bool,
    /// When the page joined, in milliseconds since the epoch (0 until it says).
    pub(crate) since: u64,
    pub(crate) muted: bool,
    pub(crate) push_to_talk: bool,
    pub(crate) talking: bool,
    pub(crate) speaker: String,
}

impl Live {
    /// As the mini window reads it.
    pub(crate) fn to_json(&self) -> Value {
        json!({ "callSessionId": self.call_session_id, "name": self.name, "video": self.video, "held": self.held,
                "since": self.since, "muted": self.muted, "pushToTalk": self.push_to_talk, "talking": self.talking,
                "speaker": self.speaker })
    }
}

/// The microphone and the speaker, as the page tells them (`moquiDesktop.callStatus`).
#[derive(Debug, Default, Clone)]
pub(crate) struct Status {
    pub(crate) muted: bool,
    pub(crate) push_to_talk: bool,
    pub(crate) talking: bool,
    pub(crate) speaker: Option<String>,
    pub(crate) since: Option<f64>,
}

impl Status {
    /// From the page's JSON: anything not of its kind is false or none.
    pub(crate) fn from_json(value: &Value) -> Status {
        let flag = |name: &str| value[name].as_bool().unwrap_or(false);
        Status {
            muted: flag("muted"),
            push_to_talk: flag("pushToTalk"),
            talking: flag("talking"),
            speaker: value["speaker"].as_str().map(str::to_string),
            since: value["since"].as_f64(),
        }
    }
}

/// The host's call controls: the live call, and whether the user closed the mini window since the main window was
/// last in front.
#[derive(Default)]
pub(crate) struct Calls {
    inner: Mutex<Inner>,
}

#[derive(Default)]
struct Inner {
    live: Option<Live>,
    dismissed: bool,
}

/// What the page told: the call's new state, or an error for a state the host does not know. Answers whether the call
/// changed. A state of another call than the live one changes nothing, but `joined`, which makes it the live one.
pub(crate) fn told(live: &mut Option<Live>, id: &str, state: &str, name: Option<&str>) -> Result<bool, String> {
    if id.is_empty() {
        return Err("no call".to_string());
    }
    let ours = live.as_ref().is_some_and(|live| live.call_session_id == id);
    match state {
        "joined" => {
            let name = crate::bridge::clip(name.unwrap_or(""), NAME_MAX);
            match live.as_mut().filter(|_| ours) {
                Some(live) => {
                    live.held = false;
                    if !name.is_empty() {
                        live.name = name;
                    }
                }
                None => {
                    *live = Some(Live {
                        call_session_id: id.to_string(),
                        name,
                        ..Live::default()
                    })
                }
            }
            Ok(true)
        }
        "voice" | "video" => Ok(match live.as_mut().filter(|_| ours) {
            Some(live) => {
                live.video = state == "video";
                live.held = false;
                true
            }
            None => false,
        }),
        "held" => Ok(match live.as_mut().filter(|_| ours) {
            Some(live) => {
                live.held = true;
                true
            }
            None => false,
        }),
        "left" => Ok(if ours {
            *live = None;
            true
        } else {
            false
        }),
        // the mobile app's call screen shown or gone: the desktop has none
        "screen" | "offScreen" => Ok(false),
        _ => Err(format!("not a call state: {state}")),
    }
}

/// The page's microphone and speaker for the live call; answers whether it changed.
pub(crate) fn status(live: &mut Option<Live>, id: &str, status: &Status) -> bool {
    let Some(live) = live.as_mut().filter(|live| live.call_session_id == id) else {
        return false;
    };
    let before = live.clone();
    live.muted = status.muted;
    live.push_to_talk = status.push_to_talk;
    live.talking = status.talking;
    if let Some(speaker) = &status.speaker {
        live.speaker = crate::bridge::clip(speaker, NAME_MAX);
    }
    if let Some(since) = status.since.filter(|since| since.is_finite() && *since > 0.0) {
        live.since = since as u64;
    }
    *live != before
}

/// What the global key does to the live call: with push-to-talk, talk while it is held; else a press toggles the
/// microphone. Nothing with no call or a call on hold.
pub(crate) fn key_action(live: Option<&Live>, pressed: bool) -> Option<&'static str> {
    let live = live.filter(|live| !live.held)?;
    match (live.push_to_talk, pressed) {
        (true, true) => Some("talk-down"),
        (true, false) => Some("talk-up"),
        (false, true) => Some("toggle"),
        (false, false) => None,
    }
}

/// What the host runs in the main window's page for `action`; none for an action it does not know.
pub(crate) fn act_script(action: &str) -> Option<String> {
    ACTIONS.contains(&action).then(|| {
        format!(
            "window.moqui && moqui.call && typeof moqui.call.hostAction === \"function\" && moqui.call.hostAction(\"{action}\")"
        )
    })
}

/// The mini window's capability: its commands, to the app's own page in its webview (Tauri counts it as local).
pub(crate) fn capability() -> CapabilityBuilder {
    PERMISSIONS.iter().fold(
        CapabilityBuilder::new("call-mini").local(true).webview(MINI),
        |capability, permission| capability.permission(*permission),
    )
}

/// Whether the mini window may go to `url`: its own page only.
pub(crate) fn stays(url: &Url, base: &Url) -> bool {
    url.origin() == base.origin() && url.path() == "/call.html"
}

fn pages_base(app: &AppHandle) -> Url {
    crate::splash::base_for(app.config().build.dev_url.as_ref().filter(|_| tauri::is_dev()))
}

fn live_json(live: Option<&Live>) -> Value {
    live.map_or(Value::Null, Live::to_json)
}

/// The live call, for the browser's call chip: null when there is none.
pub(crate) fn live_json_of(app: &AppHandle) -> Value {
    app.try_state::<Calls>().map_or(Value::Null, |calls| {
        live_json(moqui_lib::sync::lock(&calls.inner).live.as_ref())
    })
}

/// Ask the main window's page to do `action` to its call.
pub(crate) fn act(app: &AppHandle, action: &str) {
    let Some(script) = act_script(action) else {
        return;
    };
    match app.get_webview_window("main") {
        Some(window) => {
            if let Err(err) = window.eval(script) {
                tracing::warn!("The call's page was not asked to {action}: {err}");
            }
        }
        None => tracing::debug!("No main window for the call's {action}"),
    }
}

/// The global key pressed or released.
pub(crate) fn key(app: &AppHandle, pressed: bool) {
    let calls = app.state::<Calls>();
    let action = key_action(moqui_lib::sync::lock(&calls.inner).live.as_ref(), pressed);
    if let Some(action) = action {
        act(app, action);
    }
}

/// The main window came in front (the mini window goes, and comes back the next time it leaves) or left it (the
/// mini window shows while a call is live, unless the user closed it).
pub(crate) fn main_focus(app: &AppHandle, focused: bool) {
    let Some(calls) = app.try_state::<Calls>() else {
        return;
    };
    let show = {
        let mut inner = moqui_lib::sync::lock(&calls.inner);
        if focused {
            inner.dismissed = false;
        }
        !focused && !inner.dismissed && inner.live.is_some()
    };
    if show {
        show_mini(app);
    } else if focused {
        hide_mini(app);
    }
}

/// The call changed: the mini window hears of it, goes with the call, and shows when the call starts while the main
/// window is not in front.
fn changed(app: &AppHandle, started: bool) {
    let (live, dismissed) = {
        let calls = app.state::<Calls>();
        let inner = moqui_lib::sync::lock(&calls.inner);
        (inner.live.clone(), inner.dismissed)
    };
    // the browser's call chip (plans/archive/Autofill-Tools.md §3.9)
    crate::browser::chrome::tell(app);
    if live.is_none() {
        hide_mini(app);
        return;
    }
    if let Some(window) = app.get_webview_window(MINI) {
        let script = format!("window.callChanged && window.callChanged({})", live_json(live.as_ref()));
        let _ = window.eval(script);
    }
    let main_in_front = app
        .get_webview_window("main")
        .and_then(|window| window.is_focused().ok())
        .unwrap_or(false);
    if started && !main_in_front && !dismissed {
        show_mini(app);
    }
}

fn hide_mini(app: &AppHandle) {
    if let Some(window) = app.get_webview_window(MINI) {
        let _ = window.hide();
    }
}

/// Show the mini window, making it when there is none, at the top right of the screen, without taking the focus from
/// the application the user is in.
fn show_mini(app: &AppHandle) {
    let handle = app.clone();
    let shown = app.run_on_main_thread(move || {
        if let Some(window) = handle.get_webview_window(MINI) {
            let _ = window.show();
            let _ = window.eval("window.callShown && window.callShown()");
            return;
        }
        let base = pages_base(&handle);
        let built = WebviewWindowBuilder::new(&handle, MINI, WebviewUrl::App("call.html".into()))
            .title("Call")
            .inner_size(320.0, 132.0)
            .resizable(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .focused(false)
            .visible(false)
            .on_navigation(move |url| stays(url, &base))
            .on_new_window(|_, _| NewWindowResponse::Deny)
            .on_download(|_, _| false)
            .build();
        match built {
            Ok(window) => {
                if let Ok(Some(monitor)) = window.current_monitor() {
                    let scale = monitor.scale_factor();
                    let area = monitor.work_area();
                    let width = (320.0 * scale) as i32;
                    let x = area.position.x + area.size.width as i32 - width - (16.0 * scale) as i32;
                    let y = area.position.y + (16.0 * scale) as i32;
                    let _ = window.set_position(PhysicalPosition::new(x, y));
                }
                // closed by the user: hidden until the main window has been in front again
                let closing = handle.clone();
                window.on_window_event(move |event| {
                    if let WindowEvent::CloseRequested { api, .. } = event {
                        api.prevent_close();
                        moqui_lib::sync::lock(&closing.state::<Calls>().inner).dismissed = true;
                        hide_mini(&closing);
                    }
                });
                let _ = window.show();
            }
            Err(err) => tracing::error!("The call's mini window did not open: {err}"),
        }
    });
    if let Err(err) = shown {
        tracing::error!("The call's mini window did not open: {err}");
    }
}

/// Only the main window's own webview tells the host of its call.
fn from_main(webview: &Webview) -> Result<(), String> {
    if webview.label() == "main" {
        Ok(())
    } else {
        Err("not the main window".to_string())
    }
}

/// Only the mini window's own page calls its commands: its label and its document.
fn from_mini(webview: &Webview) -> Result<(), String> {
    let at_home = webview
        .url()
        .is_ok_and(|url| stays(&url, &pages_base(webview.app_handle())));
    if webview.label() == MINI && at_home {
        Ok(())
    } else {
        Err("not the call's mini window".to_string())
    }
}

/// The page's call joined, its kind (voice or video), held or left.
#[tauri::command]
pub(crate) async fn call_state(
    app: AppHandle,
    webview: Webview,
    call_session_id: String,
    state: String,
    name: Option<String>,
) -> Result<(), String> {
    from_main(&webview)?;
    let calls = app.state::<Calls>();
    let changed_now = told(
        &mut moqui_lib::sync::lock(&calls.inner).live,
        &call_session_id,
        &state,
        name.as_deref(),
    )?;
    if changed_now {
        changed(&app, state == "joined");
    }
    Ok(())
}

/// The page's microphone and who speaks in its call.
#[tauri::command]
pub(crate) async fn call_status(
    app: AppHandle,
    webview: Webview,
    call_session_id: String,
    status: Value,
) -> Result<(), String> {
    from_main(&webview)?;
    let calls = app.state::<Calls>();
    let given = Status::from_json(&status);
    let changed_now = self::status(&mut moqui_lib::sync::lock(&calls.inner).live, &call_session_id, &given);
    if changed_now {
        changed(&app, false);
    }
    Ok(())
}

/// The live call, for the mini window: null when there is none.
#[tauri::command]
pub(crate) async fn call_mini_state(app: AppHandle, webview: Webview) -> Result<Value, String> {
    from_mini(&webview)?;
    let calls = app.state::<Calls>();
    let live = moqui_lib::sync::lock(&calls.inner).live.clone();
    Ok(live_json(live.as_ref()))
}

/// The mini window's buttons: an action of [`ACTIONS`], `show` (the main window in front) or `close`.
#[tauri::command]
pub(crate) async fn call_mini_act(app: AppHandle, webview: Webview, action: String) -> Result<(), String> {
    from_mini(&webview)?;
    match action.as_str() {
        "show" => crate::show_main(&app),
        "close" => {
            moqui_lib::sync::lock(&app.state::<Calls>().inner).dismissed = true;
            hide_mini(&app);
        }
        action if ACTIONS.contains(&action) => act(&app, action),
        _ => return Err(format!("not a call action: {action}")),
    }
    Ok(())
}

#[cfg(test)]
#[path = "call_tests.rs"]
mod tests;
