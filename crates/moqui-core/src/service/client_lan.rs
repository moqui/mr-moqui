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
//! server on a local address when its public name cannot be reached, the pins of the keys its cluster's members present
//! there and this one's addresses, for `/qapps/clientConfig` (`server.features.lan`), to the apps alone (a request
//! signed in by a device's key). An app keeps exactly the pins listed, so a key that was replaced is no longer taken
//! once it asked again. The host's LAN path publishes this member's ([`publish`]) when its HTTPS listener starts with
//! the path on, or says it is off ([`publish_off`]); each member's pin is on its row ([`crate::cluster::lan_pins`]).

use std::collections::BTreeMap;
use std::sync::{Arc, RwLock};

use moqui_lib::error::Error as LibError;
use moqui_lib::object::Value;

use crate::context::{ExecutionContext, ExecutionContextFactory};
use crate::entity::EntityFacade;

/// The local addresses of this server as `host:port`, read at each call: a DHCP lease or a new interface counts at once.
pub type Addresses = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// What the host said of its LAN path.
#[derive(Default)]
enum Path {
    /// Nothing yet: the listeners are not up, or the host has no LAN path at all.
    #[default]
    Unknown,
    Off,
    On(String, Addresses),
}

/// What the host published of its LAN path, per factory.
#[derive(Default)]
struct Published(RwLock<Path>);

/// Publish the LAN path of `factory`'s server: `pin`, the SHA-256 of the key it presents for `moqui-lan/1` (hex), and
/// its local `addresses`. The pin goes on this member's row too.
pub fn publish(factory: &ExecutionContextFactory, pin: String, addresses: Addresses) {
    let published = factory.extension(|_| Published::default());
    crate::cluster::set_lan_pin(factory, &pin);
    *moqui_lib::sync::write(&published.0) = Path::On(pin, addresses);
}

/// Say that `factory`'s server has no LAN path (turned off, or HTTPS does not serve): no pin on its row.
pub fn publish_off(factory: &ExecutionContextFactory) {
    let published = factory.extension(|_| Published::default());
    crate::cluster::set_lan_pin(factory, "");
    *moqui_lib::sync::write(&published.0) = Path::Off;
}

/// The published pin and addresses of `factory`'s server, if its LAN path is on.
#[must_use]
pub fn published(factory: &ExecutionContextFactory) -> Option<(String, Vec<String>)> {
    let published = factory.extension_if_present::<Published>()?;
    let read = moqui_lib::sync::read(&published.0);
    match &*read {
        Path::On(pin, addresses) => Some((pin.clone(), addresses())),
        Path::Off | Path::Unknown => None,
    }
}

/// Whether the host said that `factory`'s server has no LAN path, not only nothing yet.
fn is_off(factory: &ExecutionContextFactory) -> bool {
    factory
        .extension_if_present::<Published>()
        .is_some_and(|published| matches!(*moqui_lib::sync::read(&published.0), Path::Off))
}

pub(in crate::service) fn register(
    map: &mut BTreeMap<&'static str, crate::service::rust_services::RustServiceFn>,
) -> Result<(), String> {
    crate::rust_service!(map, get_client_lan)?;
    Ok(())
}

/// `get#ClientLan`: `pins`, `pin` and `addresses` for a request signed in by a device's key (`login_key` of the desktop
/// or mobile app, `ec.user.loginKeyKind` `device`), the only client that can pin; empty for any other sign-in (a
/// browser, a storefront user, an access token) or when nobody is signed in. `pins` is every member's, this one's
/// first, and left out when the members cannot be read, which an app does not take as a list. `off` is true only when
/// this server said its LAN path is off and no member has one.
fn get_client_lan(
    _parameters: &BTreeMap<String, Value>,
    facade: &EntityFacade,
) -> Result<BTreeMap<String, Value>, LibError> {
    let signed_in = crate::user::current_username()
        .ok()
        .flatten()
        .is_some_and(|name| !name.is_empty());
    let device = crate::user::login_key_kind() == Some(crate::user::LoginKeyKind::Device);
    if !(signed_in && device) {
        return Ok(BTreeMap::new());
    }
    let Some(factory) = ExecutionContext::with_current(|ec| Arc::clone(ec.factory())) else {
        return Ok(BTreeMap::new());
    };
    let listed = match crate::cluster::lan_pins(&factory, facade) {
        Ok(pins) => Some(pins),
        Err(err) => {
            tracing::warn!("The LAN pins of the cluster's members were not read: {err}");
            None
        }
    };
    Ok(answer(published(&factory), listed, is_off(&factory)))
}

/// `get#ClientLan`'s answer: `own` this server's pin and addresses, `listed` the pins of the members' rows (none when
/// they were not read), `off` whether this server said its path is off.
fn answer(own: Option<(String, Vec<String>)>, listed: Option<Vec<String>>, off: bool) -> BTreeMap<String, Value> {
    let texts = |list: Vec<String>| Value::List(list.into_iter().map(Value::string).collect());
    let mut out = BTreeMap::new();
    let read = listed.is_some();
    let (own_pin, addresses) = own.map_or((None, Vec::new()), |(pin, addresses)| (Some(pin), addresses));
    // each once, this member's first
    let mut pins: Vec<String> = Vec::new();
    for pin in own_pin.into_iter().chain(listed.unwrap_or_default()) {
        if !pins.contains(&pin) {
            pins.push(pin);
        }
    }
    let Some(first) = pins.first() else {
        if read && off {
            out.insert("off".to_string(), Value::Bool(true));
        }
        return out;
    };
    // `pin` alone is what an app from before the list reads
    out.insert("pin".to_string(), Value::string(first));
    out.insert("addresses".to_string(), texts(addresses));
    if read {
        out.insert("pins".to_string(), texts(pins));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::answer;
    use moqui_lib::object::{to_plain_string, Value};

    fn texts(value: Option<&Value>) -> Vec<String> {
        match value {
            Some(Value::List(list)) => list.iter().map(to_plain_string).collect(),
            _ => Vec::new(),
        }
    }

    /// An app gets every member's pin, this one's first and as the one pin an older app reads; a member with its own
    /// path off still names the others'. Off is said only when that is known of all; what was not read is left out.
    #[test]
    fn the_answer_lists_every_members_pin_and_says_off_only_when_it_is_known() {
        let own = || Some(("a1".to_string(), vec!["10.0.0.5:443".to_string()]));
        let list = |pins: &[&str]| Some(pins.iter().map(ToString::to_string).collect::<Vec<_>>());
        let both = answer(own(), list(&["b2", "a1"]), false);
        assert_eq!(texts(both.get("pins")), ["a1", "b2"]);
        assert_eq!(both.get("pin").map(to_plain_string).as_deref(), Some("a1"));
        assert_eq!(texts(both.get("addresses")), ["10.0.0.5:443"]);

        let others = answer(None, list(&["b2"]), true);
        assert_eq!(texts(others.get("pins")), ["b2"]);
        assert_eq!(others.get("pin").map(to_plain_string).as_deref(), Some("b2"));
        assert!(!others.contains_key("off"));

        assert!(matches!(
            answer(None, list(&[]), true).get("off"),
            Some(Value::Bool(true))
        ));
        assert!(answer(None, list(&[]), false).is_empty(), "still starting");
        assert!(answer(None, None, true).is_empty(), "the members were not read");
        let alone = answer(own(), None, false);
        assert!(alone.contains_key("pin") && !alone.contains_key("pins"));
    }
}
