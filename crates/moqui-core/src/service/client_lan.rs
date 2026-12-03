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

//! `org.moqui.edge.ClientSyncServices.get#ClientLan` (plans/archive/Chat-Mesh.md §4.8): what an app needs to reach this
//! server on a local address when its public name cannot be reached, the pin of the key it presents there and those
//! addresses, for `/qapps/clientConfig` (`server.features.lan`), to the apps alone (a request signed in by a device's
//! key). The host's LAN path publishes them ([`publish`]) when
//! its HTTPS listener starts with the path on; in a host without it, or with it off, the answer is empty and the app
//! never leaves the public name.

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;

/// The local addresses of this server as `host:port`, read at each call: a DHCP lease or a new interface counts at once.
pub type Addresses = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// What the host published of its LAN path, per factory.
#[derive(Default)]
struct Published(RwLock<Option<(String, Addresses)>>);

/// Publish the LAN path of `factory`'s server: `pin`, the SHA-256 of the key it presents for `moqui-lan/1` (hex), and
/// its local `addresses`.
pub fn publish(factory: &ExecutionContextFactory, pin: String, addresses: Addresses) {
    let published = factory.extension(|_| Published::default());
    *moqui_lib::sync::write(&published.0) = Some((pin, addresses));
}

/// The published pin and addresses of `factory`'s server, if its LAN path is on.
#[must_use]
pub fn published(factory: &ExecutionContextFactory) -> Option<(String, Vec<String>)> {
    let published = factory.extension_if_present::<Published>()?;
    let read = moqui_lib::sync::read(&published.0);
    let (pin, addresses) = read.as_ref()?;
    Some((pin.clone(), addresses()))
}

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    crate::rust_service!(map, get_client_lan)?;
    Ok(())
}

/// `get#ClientLan`: `pin` and `addresses` for a request signed in by a device's key (`login_key` of the desktop or
/// mobile app, `ec.user.loginKeyKind` `device`), the only client that can pin; empty for any other sign-in (a browser,
/// a storefront user, an access token), when the server has no LAN path, or when nobody is signed in.
fn get_client_lan(
    _parameters: &BTreeMap<String, Value>,
    _facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let mut out = BTreeMap::new();
    let signed_in = crate::user::current_username()
        .ok()
        .flatten()
        .is_some_and(|name| !name.is_empty());
    let device = crate::user::login_key_kind() == Some(crate::user::LoginKeyKind::Device);
    let found = (signed_in && device)
        .then(|| ExecutionContext::with_current(|ec| published(ec.factory())).flatten())
        .flatten();
    if let Some((pin, addresses)) = found {
        out.insert("pin".to_string(), Value::string(pin));
        out.insert(
            "addresses".to_string(),
            Value::List(addresses.into_iter().map(Value::string).collect()),
        );
    }
    Ok(out)
}
