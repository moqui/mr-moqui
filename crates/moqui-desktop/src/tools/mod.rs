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

//! The app's own tools beside the pages (plans/archive/Autofill-Tools.md): the host's vault session ([`host`]) and the quick
//! viewer ([`viewer`]), opened from the tray and a global key ([`keys`]), and the call controls ([`call`]): the
//! main window's call in a mini window over the other applications, and the global call key. They are the app's
//! bundled pages with commands of their own, never a server's page, so what they show of the vault does not depend on
//! code a server sent.

pub(crate) mod call;
pub(crate) mod host;
pub(crate) mod keys;
pub(crate) mod viewer;

use std::sync::Arc;

use tauri::{AppHandle, Manager};

/// Set the tools up for this run: the viewer's and the call mini window's capabilities, the node modes' vault
/// sessions (locked with the computer's lock and sleep, as the client's are), and the global keys.
pub(crate) fn setup(app: &AppHandle, node: bool) {
    if let Err(err) = app.add_capability(viewer::capability()) {
        tracing::error!("The quick viewer has no commands: {err}");
    }
    if let Err(err) = app.add_capability(call::capability()) {
        tracing::error!("The call's mini window has no commands: {err}");
    }
    if let Err(err) = app.add_capability(crate::browser::chrome::capability()) {
        tracing::error!("The web tabs' chrome has no commands: {err}");
    }
    if node {
        match app.path().app_config_dir() {
            Ok(dir) => {
                let vault = Arc::new(host::NodeVault::open(&dir));
                let locking = Arc::clone(&vault);
                crate::client::screen_lock::watch(Box::new(move || locking.vaults.lock_all()));
                app.manage(vault);
            }
            Err(err) => tracing::error!("The app's tools have no vault: no config directory ({err})"),
        }
    }
    keys::register(app);
}

#[cfg(test)]
mod tests;
