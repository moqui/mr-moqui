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

//! Framework. Synchronous and multi-threaded. No listen socket and no database driver.

pub mod apart;
pub mod backup;
pub mod build_info;
pub mod built_in;
pub mod cluster;
pub mod comms;
pub mod context;
pub mod devtools;
pub mod document;
pub mod drain;
pub mod edge;
pub use moqui_entity::driver;
pub mod edi;
pub mod entity;
pub mod entity_hooks;
pub mod extension;
pub mod google_auth;
pub mod l10n;
/// The host's listener registry as core reaches it (plans/archive/Runtime-Config.md §8.1).
pub mod listeners;
pub mod live_settings;
pub mod llm_hooks;
pub mod native;
pub mod notify;
pub mod outbound;
pub mod pass_authority;
pub mod print;
pub mod resource;
pub mod screen;
pub mod script;
/// The sealed start: the root key, seal.json and its unseal methods (plans/archive/Sealed-Secrets.md §3.3).
pub mod seal;
pub mod search;
/// Security events for alerts outside the server (plans/archive/Sealed-Secrets.md §3.12).
pub mod secret_log;
pub mod security_events;
pub mod service;
pub mod sftp;
pub mod sso;
pub mod startup;
pub mod surface;
pub mod telemetry;
pub mod terminal;
// the in-memory entity facade of the tests, here and in moqui-llm's (the test-support feature)
#[cfg(any(test, feature = "test-support"))]
#[doc(hidden)]
pub use moqui_entity::testing;
pub use moqui_entity::transaction;
pub mod user;
/// Where the framework reaches the vault server: a script's leased value, and the guard on stored calls.
pub mod vault_hooks;
pub mod watch;
pub mod web;
/// A workbook on the IronCalc engine, for the xlsx writers (plans/archive/IronCalc-DB.md).
#[cfg(feature = "xlsx")]
pub mod workbook;

/// Marker so the host links this crate.
pub fn candidate() -> &'static str {
    let _ = moqui_db::candidate();
    moqui_lib::candidate()
}
