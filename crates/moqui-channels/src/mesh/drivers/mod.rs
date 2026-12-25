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

//! The networks the mesh adapter drives, a driver each (plans/archive/Chat-Mesh.md §4.1, CM13). The adapter, its radios
//! and sessions work through moqui-mesh's [`MeshNetwork`] and the network's [`NetworkTraits`]; a driver holds what
//! stays its network's own:
//!
//! - a [`Driver`]: the network's names in data (the adapter's name, the `ChatBridge` type, the `ChatAddress` network)
//!   and how one of its radios is opened from its `MeshRadio` row;
//! - a [`RadioDriver`]: an open radio, which beyond the trait sets the bridge's channels on the radio, estimates
//!   airtime and reads the radio's own count, and gives the radio's advert position and a node's heard one.
//!
//! [`meshcore`] is the first; [`meshtastic`] drives a radio running Meshtastic through its helper process (bridge type
//! `CbtMeshtastic`, CM11b). Each adapter instance runs one driver, so a node's bridges of each type have their own
//! coordinator.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::service::chat_bridge::BridgeInfo;
use moqui_mesh::{ChannelRef, ConnectOptions, MeshNetwork, NetworkId, NetworkTraits, NodeKey, RadioSettings};

use super::radio::RadioRow;

pub mod meshcore;
pub mod meshtastic;

/// A kind of network the adapter drives. See the module notes.
pub trait Driver: Send + Sync + 'static {
    fn network(&self) -> NetworkId;
    /// The adapter's name, a `ChatBridge`'s `adapterName` (`meshcore`).
    fn adapter(&self) -> &'static str;
    /// The `ChatBridge.typeEnumId` of its bridges (`CbtMeshCore`).
    fn bridge_type(&self) -> &'static str;
    /// The `ChatAddress.networkEnumId` of its registered addresses (`MnMeshCore`).
    fn network_enum(&self) -> &'static str;
    /// Its traits before a radio is open (the adapter's capabilities); an open radio's own say the same.
    fn traits(&self) -> NetworkTraits;
    /// Opens the radio `row` names. The connection opens in the background and again after each loss.
    ///
    /// # Errors
    ///
    /// No way to reach it in the row, or one the rules refuse (a TCP host that is not local).
    fn open(&self, row: &RadioRow, options: ConnectOptions) -> Result<Arc<dyn RadioDriver>, String>;
    /// Whether its radios take their clock from the server (MeshCore's does; a radio running Meshtastic keeps its own
    /// from its clients and the mesh), so the clock rule of plans/archive/Chat-Mesh.md §4.2 applies to them (CM15).
    fn takes_clock(&self) -> bool {
        true
    }
}

/// A position a node advertised, as the radio heard it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeardPosition {
    pub latitude: f64,
    pub longitude: f64,
    /// When the node advertised it, Unix milliseconds by the radio's clock.
    pub observed_ms: Option<i64>,
}

/// What a radio's driver says of it beyond the trait, for its row and the Mesh section (CM11b): a helper's radio's
/// helper, region, preset and utilisation. `None` fields are not written.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RadioReport {
    /// Whether the helper's program was found when last started.
    pub helper_found: Option<bool>,
    /// The helper's name and version, as its hello said them.
    pub helper: Option<String>,
    pub region: Option<String>,
    pub preset: Option<String>,
    pub firmware: Option<String>,
    /// Percent of the channel's time in use, by every sender.
    pub channel_util_pct: Option<f64>,
    /// Percent of the last hour the radio spent sending.
    pub air_util_tx_pct: Option<f64>,
}

/// What [`RadioDriver::sync_channels`] did.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Synced {
    /// The channel of each room set on the radio.
    pub slots: HashMap<String, ChannelRef>,
    /// Every channel asked for is set and every one left over cleared: nothing is left to try again.
    pub whole: bool,
    /// The names of the channels asked for that the radio has no slot left for.
    pub no_slot: Vec<String>,
}

/// An open radio of a [`Driver`]: the network trait and what the adapter needs beyond it.
pub trait RadioDriver: MeshNetwork {
    /// Sets the channels of the bridge's mappings (`wanted`, external room ids `ch:<name>`, sorted) on the radio, with
    /// what was set before (`before`) and the rooms whose mapping ended while this session did not run (`ended`), whose
    /// channel the radio may have kept. One that cannot be set is logged and left out.
    fn sync_channels(
        &self,
        bridge: &BridgeInfo,
        wanted: &[String],
        before: &HashMap<String, ChannelRef>,
        ended: &[String],
    ) -> Synced;
    /// The channel everyone on the network hears (MeshCore's public channel), for an administrator's test send.
    fn public_channel(&self) -> Option<ChannelRef>;
    /// The radio's region preset and name as it last said them, without asking it.
    fn preset(&self) -> Option<RadioSettings>;
    /// A direct message's estimated time on air.
    fn direct_airtime(&self, text: &str) -> Duration;
    /// A channel message's estimated time on air, with what the radio adds to it.
    fn channel_airtime(&self, text: &str) -> Duration;
    /// The radio's own count of its time sending, seconds since it started, where its firmware gives one.
    fn radio_airtime_secs(&self) -> Option<u32>;
    /// The radio's own share of the last hour it spent sending, percent, and a count that moves when that figure
    /// changes, for a network whose airtime is its [`moqui_mesh::AirtimeSource::RadioHourShare`].
    fn radio_air_share(&self) -> Option<(f64, u64)> {
        None
    }
    /// How a channel message's sender is shown, for a network that names its node rather than putting a name in the
    /// text: by default the node's address in hex. Never verified.
    fn node_label(&self, key: &NodeKey) -> String {
        key.to_hex()
    }
    /// Whether a send the radio says was not delivered (its reason) will not go by sending it again: then it fails
    /// rather than being tried again. By default every one is tried again.
    fn not_delivered_final(&self, reason: &str) -> bool {
        let _ = reason;
        false
    }
    /// What it says of itself beyond the trait, for its row; `None` for nothing.
    fn report(&self) -> Option<RadioReport> {
        None
    }
    /// The position the radio's own advert carries, millionths of a degree; `None` when it cannot say.
    fn advert_position(&self) -> Option<Option<(i32, i32)>>;
    /// The position a stored node last advertised.
    fn heard_position(&self, key: &NodeKey) -> Option<HeardPosition>;
    /// For a test that reaches the network's own client.
    fn as_any(&self) -> &dyn Any;
}

static DRIVERS: [&dyn Driver; 2] = [&meshcore::MESHCORE, &meshtastic::MESHTASTIC];

/// Every driver built in.
pub fn all() -> &'static [&'static dyn Driver] {
    &DRIVERS
}

/// The driver of bridges of type `bridge_type`.
pub fn by_bridge_type(bridge_type: &str) -> Option<&'static dyn Driver> {
    all().iter().copied().find(|driver| driver.bridge_type() == bridge_type)
}

/// The driver of the adapter named `adapter`.
pub fn by_adapter(adapter: &str) -> Option<&'static dyn Driver> {
    all().iter().copied().find(|driver| driver.adapter() == adapter)
}

/// The driver of a network.
pub fn by_network(network: NetworkId) -> Option<&'static dyn Driver> {
    all().iter().copied().find(|driver| driver.network() == network)
}

#[cfg(test)]
mod tests;
