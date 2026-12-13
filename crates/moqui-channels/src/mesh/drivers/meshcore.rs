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

//! MeshCore's driver (plans/archive/Chat-Mesh.md §4.2, §4.3, CM13): a companion radio on serial or TCP through
//! moqui-mesh's [`MeshCore`], bridges of type `CbtMeshCore`, registered addresses of network `MnMeshCore`. What stays
//! MeshCore's own here: its channels on numbered slots with 16-byte secrets (the public channel on slot 0, a hashtag
//! channel's secret from its name, a private one's from the bridge's configuration), the airtime estimated from its
//! region preset and a text packet's bytes with the radio's own count where its firmware has one, the radio's advert
//! position from its self info, and a stored node's position read by its key. Sender resolution by a 6-byte prefix,
//! favourite contacts and key custody are [`MeshCore`]'s implementation of the network trait.

use std::any::Any;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::service::chat_bridge::BridgeInfo;
use moqui_mesh::airtime::{channel_text_bytes, direct_text_bytes, LoraPreset};
use moqui_mesh::meshcore::consts::{DEFAULT_BAUD, DEFAULT_TCP_PORT, PUBLIC_CHANNEL_SECRET};
use moqui_mesh::meshcore::{hashtag_secret, Command, Connection, Event, MeshCore, PublicKey, Reply, Stats, StatsKind};
use moqui_mesh::{unhex, ChannelRef, ConnectOptions, MeshNetwork, NetworkId, NetworkTraits, NodeKey, RadioSettings};
use serde_json::Value as Json;

use super::{Driver, HeardPosition, RadioDriver};
use crate::mesh::radio::{connector_of, RadioRow};

/// The adapter's name.
pub const ADAPTER: &str = "meshcore";
/// The bridges' type.
pub const BRIDGE_TYPE: &str = "CbtMeshCore";
/// The registered addresses' network.
pub const NETWORK_ENUM: &str = "MnMeshCore";
/// The hops a direct send's route is taken to have, for its estimated airtime (each is a byte of the packet's path).
const DIRECT_HOPS: usize = 2;
/// The preset a radio's airtime is estimated with before it said its own: MeshCore's former EU default, SF11 at
/// 250 kHz and 4/5, slower than most.
const PRESET_UNKNOWN: (u8, u32, u8) = (11, 250_000, 5);
/// The slots a radio has when it does not say.
const SLOTS_UNKNOWN: u8 = 8;

/// MeshCore, the first network.
pub struct MeshCoreDriver;

/// The driver, as [`super::all`] lists it.
pub static MESHCORE: MeshCoreDriver = MeshCoreDriver;

impl Driver for MeshCoreDriver {
    fn network(&self) -> NetworkId {
        NetworkId::MeshCore
    }

    fn adapter(&self) -> &'static str {
        ADAPTER
    }

    fn bridge_type(&self) -> &'static str {
        BRIDGE_TYPE
    }

    fn network_enum(&self) -> &'static str {
        NETWORK_ENUM
    }

    fn traits(&self) -> NetworkTraits {
        moqui_mesh::meshcore::TRAITS
    }

    fn open(&self, row: &RadioRow, options: ConnectOptions) -> Result<Arc<dyn RadioDriver>, String> {
        let connector = connector_of(row, DEFAULT_BAUD, DEFAULT_TCP_PORT)?;
        Ok(Arc::new(MeshCore::new(Connection::start(connector, options))))
    }
}

/// What a channel slot is set to: its secret, from its name or the bridge's configuration.
fn channel_secret(bridge: &BridgeInfo, name: &str) -> Option<[u8; 16]> {
    if name.eq_ignore_ascii_case("public") {
        return Some(PUBLIC_CHANNEL_SECRET);
    }
    if name.starts_with('#') {
        return Some(hashtag_secret(name));
    }
    // a private channel's secret is kept with the bridge's other secrets (its encrypted configJson): channels.<name>
    let hex = bridge
        .config
        .get("channels")
        .and_then(|channels| channels.get(name))
        .and_then(Json::as_str)?;
    let bytes = unhex(hex.trim())?;
    bytes.try_into().ok()
}

/// The preset a radio's airtime is estimated with: its own as it said it, else [`PRESET_UNKNOWN`].
fn lora_preset(core: &MeshCore) -> LoraPreset {
    match core.self_info() {
        Some(info) if info.bandwidth_hz > 0 && info.spreading_factor > 0 => {
            LoraPreset::meshcore(info.spreading_factor, info.bandwidth_hz, info.coding_rate)
        }
        _ => LoraPreset::meshcore(PRESET_UNKNOWN.0, PRESET_UNKNOWN.1, PRESET_UNKNOWN.2),
    }
}

impl RadioDriver for MeshCore {
    /// `ch:Public` on slot 0, the others from 1 within the radio's slots; a slot set before and left over is cleared.
    fn sync_channels(
        &self,
        bridge: &BridgeInfo,
        wanted: &[String],
        before: &HashMap<String, ChannelRef>,
    ) -> HashMap<String, ChannelRef> {
        let bridge_id = &bridge.chat_bridge_id;
        let max = self
            .connection()
            .status()
            .device_info
            .and_then(|info| info.max_channels)
            .unwrap_or(SLOTS_UNKNOWN)
            .max(1);
        let mut slots: HashMap<String, ChannelRef> = HashMap::new();
        let mut next = 1u8;
        for room in wanted {
            let name = room.trim_start_matches("ch:");
            let slot = if name.eq_ignore_ascii_case("public") {
                0
            } else if next < max {
                next += 1;
                next - 1
            } else {
                tracing::warn!(
                    "Mesh radio of bridge {bridge_id}: no slot left for channel {name} ({max} on this radio)"
                );
                continue;
            };
            let Some(secret) = channel_secret(bridge, name) else {
                tracing::error!(
                    "Mesh radio of bridge {bridge_id}: channel {name} has no secret (channels.{name} in the bridge's configuration, or a #name)"
                );
                continue;
            };
            match self.set_channel(slot, name, secret) {
                Ok(()) => {
                    slots.insert(room.clone(), ChannelRef::Slot(slot));
                }
                Err(error) => {
                    tracing::error!(
                        "Mesh radio of bridge {bridge_id}: channel {name} was not set on slot {slot}: {error}"
                    )
                }
            }
        }
        for (room, channel) in before {
            let ChannelRef::Slot(slot) = channel else { continue };
            if *slot != 0 && !slots.values().any(|kept| kept == channel) {
                if let Err(error) = self.set_channel(*slot, "", [0; 16]) {
                    tracing::warn!("Mesh radio of bridge {bridge_id}: slot {slot} ({room}) was not cleared: {error}");
                }
            }
        }
        slots
    }

    fn public_channel(&self) -> Option<ChannelRef> {
        Some(ChannelRef::Slot(0))
    }

    fn preset(&self) -> Option<RadioSettings> {
        self.self_info().map(|info| RadioSettings {
            name: info.name,
            clock: None,
            frequency_khz: info.frequency_khz,
            bandwidth_hz: info.bandwidth_hz,
            spreading_factor: info.spreading_factor,
            coding_rate: info.coding_rate,
            tx_power_dbm: info.tx_power_dbm,
        })
    }

    fn direct_airtime(&self, text: &str) -> Duration {
        lora_preset(self).time_on_air(direct_text_bytes(text.len(), DIRECT_HOPS))
    }

    /// The radio sends its own name, `: ` and the text.
    fn channel_airtime(&self, text: &str) -> Duration {
        let name = self.identity().map_or(0, |identity| identity.name.len());
        lora_preset(self).time_on_air(channel_text_bytes(name + 2 + text.len()))
    }

    /// Protocol v8 and later count it; none from older firmware.
    fn radio_airtime_secs(&self) -> Option<u32> {
        match self.request(Command::GetStats(StatsKind::Radio)) {
            Ok(Reply::Frame(Event::Stats(Stats::Radio { tx_air_secs, .. }))) => Some(tx_air_secs),
            _ => None,
        }
    }

    /// None advertised is `0, 0` on a MeshCore radio.
    fn advert_position(&self) -> Option<Option<(i32, i32)>> {
        let info = self.self_info()?;
        Some((info.lat_e6 != 0 || info.lon_e6 != 0).then_some((info.lat_e6, info.lon_e6)))
    }

    /// A stored node's advert comes by key alone: the contact is read for its position and the advert's time.
    fn heard_position(&self, key: &NodeKey) -> Option<HeardPosition> {
        let public = <[u8; 32]>::try_from(key.0.as_slice()).ok()?;
        let contact = match self.request(Command::GetContactByKey(PublicKey(public))) {
            Ok(Reply::Frame(Event::Contact(contact))) => contact,
            Ok(_) => return None,
            Err(error) => {
                tracing::debug!("Mesh: an address's advert was not read: {error}");
                return None;
            }
        };
        let (latitude, longitude) = contact.position()?;
        Some(HeardPosition {
            latitude,
            longitude,
            observed_ms: (contact.last_advert != 0).then(|| i64::from(contact.last_advert) * 1000),
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

/// The MeshCore radio under a driver, for the tests that read its connection and self info.
#[cfg(test)]
impl dyn RadioDriver {
    fn meshcore(&self) -> &MeshCore {
        self.as_any().downcast_ref::<MeshCore>().expect("a MeshCore radio")
    }

    pub(crate) fn connection(&self) -> &Connection {
        self.meshcore().connection()
    }

    pub(crate) fn self_info(&self) -> Option<moqui_mesh::meshcore::SelfInfo> {
        self.meshcore().self_info()
    }
}
