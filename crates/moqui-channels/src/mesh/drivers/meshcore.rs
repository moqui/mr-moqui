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
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use moqui_core::service::chat_bridge::BridgeInfo;
use moqui_mesh::airtime::{channel_text_bytes, direct_text_bytes, LoraPreset};
use moqui_mesh::meshcore::consts::{DEFAULT_BAUD, DEFAULT_TCP_PORT, PUBLIC_CHANNEL_SECRET};
use moqui_mesh::meshcore::{hashtag_secret, Command, Connection, Event, MeshCore, PublicKey, Reply, Stats, StatsKind};
use moqui_mesh::{unhex, ChannelRef, ConnectOptions, MeshNetwork, NetworkId, NetworkTraits, NodeKey, RadioSettings};
use serde_json::Value as Json;

use super::{Driver, HeardPosition, RadioDriver, Synced};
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

/// A slot the radio has set: its number, the channel's name and secret.
type Kept = (u8, String, [u8; 16]);

/// The slots of a radio but the public channel's, as far as they were read.
#[derive(Default)]
struct Slots {
    /// Those set.
    kept: Vec<Kept>,
    /// Those read, set or not: a new channel goes on no other.
    read: HashSet<u8>,
}

/// The slots the radio has now but the public channel's: what it kept while the server did not run, so what waits on the
/// radio for a channel is still that channel's, and what its person set. It stops at a slot that is not read.
fn slots_kept(core: &MeshCore, bridge_id: &str, max: u8) -> Slots {
    let mut slots = Slots::default();
    for slot in 1..max {
        match core.request(Command::GetChannel(slot)) {
            Ok(Reply::Frame(Event::ChannelInfo { name, secret, .. })) if secret != [0; 16] => {
                slots.kept.push((slot, name, secret));
            }
            Ok(_) => {}
            Err(error) => {
                tracing::debug!("Mesh radio of bridge {bridge_id}: slot {slot} was not read: {error}");
                return slots;
            }
        }
        slots.read.insert(slot);
    }
    slots
}

/// Whether the radio has `name` with `secret` on `slot` already, so it is not written again.
fn is_set(core: &MeshCore, slot: u8, name: &str, secret: [u8; 16]) -> bool {
    matches!(core.request(Command::GetChannel(slot)),
        Ok(Reply::Frame(Event::ChannelInfo { name: on, secret: of, .. })) if on == name && of == secret)
}

/// The slot of each of `wanted` (a room with its channel's secret) from 1 within `max`: the one it has in `before`, else
/// the one the radio `kept` for it, else one of those `read` with no channel on it or with one of the bridge's that `ended`,
/// an empty one first: a channel the radio has that was never the bridge's keeps its slot. A slot of `before` whose room
/// is not wanted any longer is given to no other room now, as what was heard on it may still be on its way; one with no
/// slot left is left out.
fn slots_for<'a>(
    wanted: &[(&'a str, [u8; 16])],
    before: &HashMap<String, ChannelRef>,
    kept: &[(u8, [u8; 16])],
    ended: &HashSet<u8>,
    read: &HashSet<u8>,
    max: u8,
) -> HashMap<&'a str, u8> {
    let set_before = |slot: u8| before.values().any(|at| *at == ChannelRef::Slot(slot));
    let mut slots: HashMap<&'a str, u8> = HashMap::new();
    for (room, secret) in wanted {
        let slot = match before.get(*room) {
            Some(ChannelRef::Slot(slot)) if (1..max).contains(slot) => Some(*slot),
            _ => kept
                .iter()
                .find(|(slot, of)| of == secret && !set_before(*slot) && !slots.values().any(|taken| taken == slot))
                .map(|(slot, _)| *slot),
        };
        if let Some(slot) = slot {
            slots.insert(*room, slot);
        }
    }
    for (room, _) in wanted {
        if slots.contains_key(room) {
            continue;
        }
        let is_held = |slot: &u8| kept.iter().any(|(held, _)| held == slot);
        let is_free = |slot: &u8| {
            read.contains(slot)
                && !set_before(*slot)
                && !slots.values().any(|taken| taken == slot)
                && (!is_held(slot) || ended.contains(slot))
        };
        let slot = (1..max).filter(is_free).min_by_key(is_held);
        if let Some(slot) = slot {
            slots.insert(*room, slot);
        }
    }
    slots
}

impl RadioDriver for MeshCore {
    /// `ch:Public` on slot 0, the others from 1 within the radio's slots, each on the slot it has while it is mapped
    /// ([`slots_for`]); a slot set before and left over is cleared, and one the radio kept for a channel of `ended`, known
    /// by its secret (by its name only where the bridge has no secret for it any more). A channel the radio has that was
    /// never this bridge's is left as it is. The radio's slots are read whenever a channel has none yet.
    fn sync_channels(
        &self,
        bridge: &BridgeInfo,
        wanted: &[String],
        before: &HashMap<String, ChannelRef>,
        ended: &[String],
    ) -> Synced {
        let bridge_id = &bridge.chat_bridge_id;
        let max = self
            .connection()
            .status()
            .device_info
            .and_then(|info| info.max_channels)
            .unwrap_or(SLOTS_UNKNOWN)
            .max(1);
        let mut slots: HashMap<String, ChannelRef> = HashMap::new();
        let mut whole = true;
        let is_public = |room: &str| room.trim_start_matches("ch:").eq_ignore_ascii_case("public");
        let mut channels: Vec<(&str, [u8; 16])> = Vec::new();
        for room in wanted {
            let name = room.trim_start_matches("ch:");
            match channel_secret(bridge, name) {
                Some(secret) => channels.push((room.as_str(), secret)),
                None => {
                    whole = false;
                    tracing::error!(
                        "Mesh radio of bridge {bridge_id}: channel {name} has no secret (channels.{name} in the bridge's configuration, or a #name)"
                    );
                }
            }
        }
        let numbered: Vec<(&str, [u8; 16])> = channels.iter().copied().filter(|(room, _)| !is_public(room)).collect();
        let is_new = |(room, _): &(&str, [u8; 16])| !before.contains_key(*room);
        let Slots { kept, read } = if numbered.iter().any(is_new) || !ended.is_empty() {
            let slots = slots_kept(self, bridge_id, max);
            whole &= slots.read.len() + 1 >= usize::from(max);
            slots
        } else {
            Slots::default()
        };
        let held: Vec<(u8, [u8; 16])> = kept.iter().map(|(slot, _, secret)| (*slot, *secret)).collect();
        // the slots the radio kept for channels of the bridge's that ended, with those channels
        let over_kept: Vec<(u8, &str)> = kept
            .iter()
            .filter_map(|(slot, name, secret)| {
                let room = ended.iter().find(|room| {
                    let of = room.trim_start_matches("ch:");
                    channel_secret(bridge, of).map_or(of == name, |of| of == *secret)
                })?;
                Some((*slot, room.as_str()))
            })
            .collect();
        let ended_slots: HashSet<u8> = over_kept.iter().map(|(slot, _)| *slot).collect();
        let numbers = slots_for(&numbered, before, &held, &ended_slots, &read, max);
        let mut no_slot = Vec::new();
        for (room, secret) in channels {
            let name = room.trim_start_matches("ch:");
            let slot = if is_public(room) {
                Some(0)
            } else {
                numbers.get(room).copied()
            };
            let Some(slot) = slot else {
                whole = false;
                no_slot.push(name.to_string());
                tracing::warn!(
                    "Mesh radio of bridge {bridge_id}: no slot left for channel {name} ({max} on this radio)"
                );
                continue;
            };
            let set = if is_set(self, slot, name, secret) {
                Ok(())
            } else {
                self.set_channel(slot, name, secret)
            };
            match set {
                Ok(()) => {
                    slots.insert(room.to_string(), ChannelRef::Slot(slot));
                }
                Err(error) => {
                    whole = false;
                    tracing::error!(
                        "Mesh radio of bridge {bridge_id}: channel {name} was not set on slot {slot}: {error}"
                    )
                }
            }
        }
        let mut over: Vec<(u8, &str)> = before
            .iter()
            .filter_map(|(room, channel)| match channel {
                ChannelRef::Slot(slot) => Some((*slot, room.as_str())),
                _ => None,
            })
            .collect();
        for (slot, room) in over_kept {
            if over.iter().all(|(at, _)| *at != slot) {
                over.push((slot, room));
            }
        }
        // a slot a wanted channel should have (its set failed) is written at the next try, not cleared now
        let is_wanted = |slot: u8| numbers.values().any(|at| *at == slot);
        for (slot, room) in over {
            if slot == 0 || is_wanted(slot) || slots.values().any(|at| *at == ChannelRef::Slot(slot)) {
                continue;
            }
            if let Err(error) = self.set_channel(slot, "", [0; 16]) {
                whole = false;
                tracing::warn!("Mesh radio of bridge {bridge_id}: slot {slot} ({room}) was not cleared: {error}");
            }
        }
        Synced { slots, whole, no_slot }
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

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};

    use moqui_mesh::ChannelRef;

    use super::slots_for;

    const SECRET: fn(u8) -> [u8; 16] = |n| [n; 16];

    fn set(slots: &HashMap<&str, u8>) -> HashMap<String, ChannelRef> {
        let slot = |(room, slot): (&&str, &u8)| ((*room).to_string(), ChannelRef::Slot(*slot));
        slots.iter().map(slot).collect()
    }

    /// Each channel keeps its slot while it is mapped, whichever others are mapped or ended, and the slot of an ended one
    /// is free again at the next change.
    #[test]
    fn a_channel_keeps_its_slot_while_others_come_and_go() {
        let (a, b, c, d) = (
            ("ch:a", SECRET(1)),
            ("ch:b", SECRET(2)),
            ("ch:c", SECRET(3)),
            ("ch:d", SECRET(4)),
        );
        let (all, none) = (HashSet::from_iter(1..8), HashSet::new());
        let first = slots_for(&[a, b, c], &HashMap::new(), &[], &none, &all, 8);
        assert_eq!(first, HashMap::from([("ch:a", 1), ("ch:b", 2), ("ch:c", 3)]));
        let ended = slots_for(&[b, c], &set(&first), &[], &none, &all, 8);
        assert_eq!(ended, HashMap::from([("ch:b", 2), ("ch:c", 3)]));
        // one ended and one mapped at once: the new one waits for no slot, and does not take the ended one's
        let both = slots_for(&[b, d], &set(&ended), &[], &none, &all, 8);
        assert_eq!(both, HashMap::from([("ch:b", 2), ("ch:d", 1)]));
        let swapped = slots_for(&[a, d], &set(&both), &[], &none, &all, 8);
        assert_eq!(swapped, HashMap::from([("ch:a", 3), ("ch:d", 1)]));
        // a radio with no other slot: the new one gets the ended one's at the next look
        let full = slots_for(&[b, c], &set(&both), &[], &none, &all, 3);
        assert_eq!(full, HashMap::from([("ch:b", 2)]));
        let next = slots_for(&[b, c], &set(&full), &[], &none, &all, 3);
        assert_eq!(next, HashMap::from([("ch:b", 2), ("ch:c", 1)]));
    }

    /// After a start of the server each channel is where the radio kept it, and a new one is on an empty slot or on one of
    /// a channel of the bridge's that ended, never on that of another channel the radio has.
    #[test]
    fn a_channel_is_where_the_radio_kept_it() {
        let kept = [(1, SECRET(9)), (2, SECRET(2)), (3, SECRET(3))];
        let (b, c, d) = (("ch:b", SECRET(2)), ("ch:c", SECRET(3)), ("ch:d", SECRET(4)));
        let none = HashSet::new();
        let of = |wanted: &[(&'static str, [u8; 16])], kept: &[(u8, [u8; 16])], ended: &HashSet<u8>, max: u8| {
            slots_for(wanted, &HashMap::new(), kept, ended, &HashSet::from_iter(1..max), max)
        };
        let slots = of(&[b, c, d], &kept, &none, 8);
        assert_eq!(slots, HashMap::from([("ch:b", 2), ("ch:c", 3), ("ch:d", 4)]));
        let full = of(&[b, d], &kept[..2], &none, 3);
        assert_eq!(full, HashMap::from([("ch:b", 2)]), "slot 1 is another channel's");
        let ended = HashSet::from([1]);
        let one_left = of(&[b, d], &kept[..2], &ended, 3);
        assert_eq!(one_left, HashMap::from([("ch:b", 2), ("ch:d", 1)]));
        let empty_first = of(&[b, d], &kept[..2], &ended, 4);
        assert_eq!(empty_first, HashMap::from([("ch:b", 2), ("ch:d", 3)]));
        // a slot that was not read is given to no new channel
        let unread = slots_for(&[b, d], &HashMap::new(), &kept[1..2], &none, &HashSet::from([2]), 8);
        assert_eq!(unread, HashMap::from([("ch:b", 2)]));
    }
}
