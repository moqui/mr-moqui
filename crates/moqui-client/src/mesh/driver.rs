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

//! The networks an app's radio may be on, a driver each (plans/archive/Chat-Mesh.md §4.7, CM13). The radio's thread,
//! the sender, linking and the key's custody work through moqui-mesh's [`MeshNetwork`] and its traits; a driver opens a
//! radio of its network on a link the app chose (serial, TCP, or the phone's own USB and Bluetooth). MeshCore is the
//! one built in; another network's driver joins [`all`].

use moqui_mesh::link::Connector;
use moqui_mesh::{ConnectOptions, MeshNetwork, NetworkId};

/// A network an app's radio may be on.
pub(crate) trait AppDriver: Send + Sync + 'static {
    fn network(&self) -> NetworkId;
    /// The serial speed of its radios (a serial link is the desktop's, feature `mesh-serial`).
    #[cfg(feature = "mesh-serial")]
    fn serial_baud(&self) -> u32;
    /// A radio of the network on `connector`; its connection opens in the background and again after each loss.
    fn open(&self, connector: Box<dyn Connector>, options: ConnectOptions) -> Box<dyn MeshNetwork>;
}

/// MeshCore's companion radio.
pub(crate) struct MeshCoreApp;

impl AppDriver for MeshCoreApp {
    fn network(&self) -> NetworkId {
        NetworkId::MeshCore
    }

    #[cfg(feature = "mesh-serial")]
    fn serial_baud(&self) -> u32 {
        moqui_mesh::meshcore::consts::DEFAULT_BAUD
    }

    fn open(&self, connector: Box<dyn Connector>, options: ConnectOptions) -> Box<dyn MeshNetwork> {
        Box::new(moqui_mesh::meshcore::MeshCore::new(
            moqui_mesh::meshcore::Connection::start(connector, options),
        ))
    }
}

static DRIVERS: [&dyn AppDriver; 1] = [&MeshCoreApp];

/// Every driver built in.
pub(crate) fn all() -> &'static [&'static dyn AppDriver] {
    &DRIVERS
}

/// The driver of a network.
pub(crate) fn by_network(network: NetworkId) -> Option<&'static dyn AppDriver> {
    all().iter().copied().find(|driver| driver.network() == network)
}

/// The driver of an account's radio: MeshCore, until a radio's setting names its network.
pub(crate) fn of_setting(_setting: &crate::account::RadioSetting) -> &'static dyn AppDriver {
    by_network(NetworkId::MeshCore).unwrap_or(&MeshCoreApp)
}

#[cfg(test)]
#[path = "driver_tests.rs"]
mod tests;
