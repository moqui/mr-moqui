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

//! Runs the Tauri build steps: the config, the capabilities and the icons, for tauri::generate_context!.
//! On Linux it also removes any unusable sandbox helper copied beside the executable.
//!
//! The app manifest names the page bridge's commands (src/bridge.rs). With it every app command is checked against
//! the ACL, also from the app's own pages, and gets an `allow-<command>` permission (`_` as `-`); only the capability
//! the bridge adds at run time grants them. `restart_node` and the `node_unlock_` commands (the node's seal prompt,
//! src/node/unlock.rs) are the splash page's: `capabilities/splash.json` grants them to the app's own pages, never to
//! the node's origin. The `client_` and `socket_` commands are the client's
//! (src/client/): its capabilities grant the shell's origin both and an app window's origin the sockets only. The
//! `outbox_`, `draft_` and `file_save` commands are the client's outbox and drafts, granted to both, each for the
//! calling window's account. The `vault_` commands are the vault module the app runs natively for the app windows' pages
//! (plans/archive/Vault-Instances.md V5), granted to the app windows only. The `viewer_` commands are the quick viewer's
//! (src/tools/viewer.rs, plans/archive/Autofill-Tools.md §3.7), granted to its own webview alone. `call_state` and
//! `call_status` are the main window's page's report of its call (src/tools/call.rs), granted with the bridge's; the
//! `call_mini_` commands are the call's mini window's, granted to its own webview alone. The `browser_` commands are
//! the web tabs' chrome's (src/browser/chrome.rs, plans/archive/Autofill-Tools.md §3.1), granted to its own webview alone.
//! The `speech_` commands are speech on the device (moqui-client-tauri's speech, plans/archive/Machine-Learning.md
//! §2.10), granted to the client's shell alone, as the `packages_` commands are.

fn main() {
    let manifest = tauri_build::AppManifest::new().commands(&[
        "notify",
        "notify_clear",
        "push_check",
        "push_test",
        "set_counts",
        "set_presence",
        "open_external",
        "desktop_print",
        "node_setup_secret",
        "secure_screen",
        "capture_sources",
        "capture_choose",
        "capture_overlay",
        "capture_ink",
        "capture_overlay_close",
        "capture_page",
        "restart_node",
        "node_unlock_shown",
        "node_unlock_answer",
        "node_unlock_save",
        "client_state",
        "client_sign_in",
        "client_send_code",
        "client_sign_out",
        "client_switch_account",
        "client_add_account",
        "client_remove_account",
        "client_open_remote",
        "client_take_open",
        "client_require_sign_in",
        "client_sign_in_closed",
        "open_in_shell",
        "client_sso_providers",
        "client_sso_start",
        "client_sso_cancel",
        "socket_open",
        "socket_send",
        "socket_close",
        "outbox_add",
        "outbox_list",
        "outbox_kinds",
        "outbox_retry",
        "outbox_discard",
        "outbox_unsent",
        "outbox_mesh",
        "client_mesh",
        "client_lan",
        "client_release",
        "draft_get",
        "draft_list",
        "draft_put",
        "draft_remove",
        "file_save",
        "vault_call",
        "vault_memory",
        "packages_list",
        "packages_download",
        "packages_cancel",
        "packages_delete",
        "packages_status",
        "packages_addresses",
        "speech_transcribe",
        "speech_speak",
        "speech_speak_stream",
        "speech_speak_stop",
        "speech_models",
        "viewer_state",
        "viewer_sign_in",
        "viewer_unlock",
        "viewer_unlock_vault",
        "viewer_restore",
        "viewer_list",
        "viewer_copy",
        "viewer_reveal",
        "viewer_code",
        "viewer_open_vault",
        "viewer_lock",
        "viewer_close",
        "call_state",
        "call_status",
        "call_mini_state",
        "call_mini_act",
        "browser_state",
        "browser_new_tab",
        "browser_move",
        "browser_place",
        "browser_open",
        "browser_close",
        "browser_select",
        "browser_navigate",
        "browser_go",
        "browser_panel",
        "browser_expand",
        "browser_bookmark",
        "browser_bookmarks",
        "browser_history",
        "browser_clear_history",
        "browser_settings",
        "browser_call",
        "browser_fill_scan",
        "browser_fill",
        "browser_fill_code",
        "browser_fill_text_code",
        "browser_find",
        "browser_find_stop",
        "browser_permission",
        "browser_permissions",
        "browser_permission_forget",
        "browser_auth_matches",
        "browser_auth_fill",
        "browser_auth_answer",
        "browser_keep_places",
        "browser_keep_file",
        "browser_share",
        "browser_assist",
        "browser_passkey",
        "browser_link",
        "browser_fill_add_site",
        "browser_fill_unlock",
        "browser_fill_profile",
        "browser_fill_save",
        "browser_fill_generate",
        "browser_fill_contacts",
        "browser_fill_contact",
        "browser_keep",
        "browser_quick_create",
    ]);
    tauri_build::try_build(tauri_build::Attributes::new().app_manifest(manifest))
        .expect("the Tauri build steps failed");
    #[cfg(unix)]
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("linux") {
        remove_unusable_helper();
    }
}

/// cef-dll-sys 156 places the runtime beside the executable on both Cargo build layouts. Chromium tries a
/// chrome-sandbox there before CHROME_DEVEL_SANDBOX. Where user namespaces are restricted, an ordinary copy
/// makes Chromium abort before it can use the installed helper chosen by desktop_dev_sandbox. Keep a developer's
/// root-owned setuid helper. The deb and rpm bundlers take their copy from the distribution itself.
#[cfg(unix)]
fn remove_unusable_helper() {
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("cargo sets OUT_DIR for a build script"));
    let profile = out
        .ancestors()
        .find(|dir| dir.file_name().is_some_and(|name| name == "build"))
        .and_then(Path::parent)
        .expect("OUT_DIR is in Cargo's build directory");
    let helper = profile.join("chrome-sandbox");
    if let Ok(meta) = std::fs::metadata(&helper) {
        let usable = meta.uid() == 0 && meta.mode() & 0o4000 != 0 && meta.mode() & 0o001 != 0;
        if !usable {
            std::fs::remove_file(&helper).unwrap_or_else(|err| panic!("removing {}: {err}", helper.display()));
        }
    }
}
