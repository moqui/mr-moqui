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
//! What proposed code is held to while it is only tried ([`moqui_lib::proposal`] has the hold): the code of a service over
//! proposed files in the sim ([`crate::service::overlay`]), and a proposed screen's preview ([`crate::screen::overlay`]).
//! Nobody approved it, and who proposed it, an agent or a user of the Dev AIDE's extend tier, may not read `runtime/.env`, the
//! conf, the logs or the database's files there: nor may the code, by its own calls or by those of the services it calls.
//!
//! It reads the files of the loaded components, which its writer reads as source, but none with a secret's name. Its services
//! call no Rust service that may read past that ([`refuse_service`]), no SQL of their own, no property or environment variable
//! and no key of the server's; a value of an encrypted field is not decrypted for them. A remote call, a program and
//! a write outside the sim are the fence's to refuse ([`crate::entity::fence`]).

use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

use moqui_lib::proposal::{self, Held};

use super::{Error, ExecutionContext};

/// `path` as it is named and with its links resolved: a component may be linked into the runtime.
fn both(path: PathBuf) -> impl Iterator<Item = PathBuf> {
    let found = std::fs::canonicalize(&path).ok();
    std::iter::once(moqui_lib::vfs::normalize(&path)).chain(found)
}

/// The directories of the components and the framework.
fn component_dirs(ec: &ExecutionContext) -> Vec<PathBuf> {
    let factory = ec.factory();
    let framework = [factory.framework_dir(), factory.framework_component_dir()].map(PathBuf::from);
    let dirs = factory.resource().component_dirs().into_iter().chain(framework);
    dirs.flat_map(both).collect()
}

/// Hold this thread to what proposed code may read, with `services` while a service of it runs. `own` are the proposal's own
/// files, whose texts stand in their places.
pub(crate) fn hold(services: bool, own: Vec<PathBuf>) -> Held {
    // the components' directories, once there is a context to ask: a preview may enter its own within the hold
    let dirs: OnceLock<Vec<PathBuf>> = OnceLock::new();
    let own: Vec<PathBuf> = own.into_iter().flat_map(both).collect();
    proposal::enter(
        Arc::new(move |path| {
            if own.iter().any(|own| own == path) {
                return true;
            }
            if dirs.get().is_none() {
                if let Some(found) = ExecutionContext::with_current(component_dirs) {
                    let _ = dirs.set(found);
                }
            }
            let Some(dirs) = dirs.get() else {
                return false;
            };
            let Some(after) = dirs
                .iter()
                .filter_map(|dir| path.strip_prefix(dir).ok())
                .min_by_key(|after| after.components().count())
            else {
                return false;
            };
            !after.components().any(|part| {
                let name = part.as_os_str().to_string_lossy();
                name.eq_ignore_ascii_case(".git") || proposal::secret_name(&name)
            })
        }),
        services,
    )
}

/// The Rust services of the framework that read nothing of the server's but its database, by how their location begins. Each
/// other one is refused to proposed code, those added later too: they read files, keys or logs, or drive what is on the host.
const DATABASE_ALONE: &[&str] = &[
    "moqui_calc::",
    "moqui_collab::",
    "moqui_core::report::",
    "moqui_core::report_alert::",
    "moqui_core::report_delivery::",
    "moqui_core::report_schedule::",
    "moqui_core::service::bucket::",
    "moqui_core::service::contacts::",
    "moqui_core::service::expressions::",
    "moqui_core::service::images::",
    "moqui_core::service::shell::",
    "moqui_core::service::spreadsheet::",
];

/// Refuse the Rust service `name` at `location` to proposed code. One of an add-on component's own crate is that component's
/// code, which this does not judge.
///
/// # Errors
///
/// The text for who wrote the code.
pub(crate) fn refuse_service(name: &str, location: &str) -> Result<(), Error> {
    let framework = location.starts_with("moqui_") || location.starts_with("dev_aide::");
    if !proposal::services_held() || !framework || DATABASE_ALONE.iter().any(|one| location.starts_with(one)) {
        return Ok(());
    }
    Err(Error::new(format!(
        "{name} is not available in a try of proposed code: it may read or change what is outside the database"
    )))
}
