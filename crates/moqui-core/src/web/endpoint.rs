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

//! The switch of a WebSocket endpoint of the `webroot` webapp: `<endpoint path="..." enabled="..."/>`, whose
//! `enabled` is `true`, `false`, or `dev` (on only on a dev instance), the XSD type `endpoint-enabled`. `/notws`,
//! `/termws` and `/agentws` read it here, and so do the Agent Code services, for which `/agentws` is the one switch
//! (plans/agent-code/14-Security.md section 1).

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

use crate::context::ExecutionContextFactory;

/// The meaning of an `enabled` value, with `dev` saying whether this is a dev instance; `None` for a value that is
/// none of `true`, `false` and `dev`.
#[must_use]
pub fn switch_on(value: &str, dev: bool) -> Option<bool> {
    match value.trim() {
        "true" => Some(true),
        "false" => Some(false),
        "dev" => Some(dev),
        _ => None,
    }
}

/// Whether the endpoint at `path` is on: its `enabled`, or `default` when the conf gives none. A value that is not
/// `true`, `false` or `dev` is logged as an error (once for each path and value) and counts as off, so a typo never
/// opens an endpoint.
#[must_use]
pub fn endpoint_on(factory: &ExecutionContextFactory, path: &str, default: &str) -> bool {
    let value = factory.webapp_child_setting("webroot", &format!("endpoint {path}"), "enabled");
    let value = if value.is_empty() { default.to_string() } else { value };
    if let Some(on) = switch_on(&value, crate::devtools::is_dev_instance()) {
        return on;
    }
    static LOGGED: OnceLock<Mutex<HashSet<(String, String)>>> = OnceLock::new();
    let first = moqui_lib::sync::lock(LOGGED.get_or_init(Mutex::default)).insert((path.to_string(), value.clone()));
    if first {
        tracing::error!(
            "the webroot endpoint {path} has enabled=\"{value}\", which is not true, false or dev; it is off"
        );
    }
    false
}

#[cfg(test)]
#[path = "endpoint_tests.rs"]
mod tests;
