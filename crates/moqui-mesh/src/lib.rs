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

//! Mesh radios for Chat (plans/archive/Chat-Mesh.md §3, §4.1): the codec of each network with no I/O of its own, the
//! links to a radio (serial, TCP) and a fake radio for tests. No framework dependency: the server's adapter, the
//! desktop app and the Android app (through moqui-client) all use it.
//!
//! - [`MeshNetwork`]: what any network offers, and [`NetworkTraits`], how networks differ (src/network.rs).
//!   [`ConnectOptions`] are a connection's, whatever its network.
//! - [`airtime`]: a LoRa packet's time on air and a MeshCore text packet's size, for the airtime budget.
//! - [`meshcore`]: MeshCore's companion protocol, the first network.
//! - [`link`]: serial (feature `serial`) and TCP (feature `tcp`) links.
//! - `fake` (feature `fake`): a fake companion radio on TCP and a small mesh of them.
//! - `helper::proto` (feature `helper-proto`): the JSON lines to a helper process that drives a radio (§4.9);
//!   `helper::network` (feature `helper`): the [`MeshNetwork`] over them, the helper started and watched as a process.
//! - `fake::helper` (feature `fake`): a fake helper of this crate's own, over in-memory pipes.

// hemp: framework:interface/MeshHelper
pub mod airtime;
#[cfg(feature = "fake")]
pub mod fake;
#[cfg(feature = "helper-proto")]
pub mod helper;
pub mod link;
pub mod meshcore;
mod network;

pub use meshcore::ConnectOptions;
pub use network::{
    hex, unhex, AckModel, AirtimeSource, AuthorPrefix, ChannelRef, DirectSend, Identity, LinkStatus, MeshContact,
    MeshError, MeshEvent, MeshNetwork, NetworkId, NetworkTraits, NodeAddress, NodeKey, NodeKind, PacketMark,
    PrivateKey, RadioSettings, RadioState, SenderMatch,
};
