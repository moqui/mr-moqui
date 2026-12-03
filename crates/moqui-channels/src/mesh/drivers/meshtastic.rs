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

//! The driver of a radio running Meshtastic (plans/archive/Chat-Mesh.md §4.9, CM11b; docs/interfaces/Chat-Mesh.md#a-radio-running-meshtastic):
//! bridges of type `CbtMeshtastic` (data only: the plan's naming rule), registered addresses of network `MnMeshtastic`,
//! the radio reached through the helper the operator installed (`mr-gpl-helper meshtastic`, GPL-3.0, a process of its
//! own; nothing of it is linked) by moqui-mesh's [`HelperNetwork`]. Not yet checked against a radio.
//!
//! - **The helper**: the program `chat/mesh@helper-command` names (by default `mr-gpl-helper` beside the server's own
//!   executable, where `./moq build` puts it, else on the `PATH`: [`helper_command`]), started with
//!   `meshtastic --serial <path>` or `meshtastic --tcp <address:port>` (port 4403 when the row has none; the TCP host
//!   checked local as a MeshCore radio's is, and the helper given the address checked, never the name). Not installed,
//!   the radio's row says so ([`moqui_mesh::helper::network::NOT_INSTALLED`]) and the other radios go on.
//! - **Who a sender is.** A registered address is the node's public key (32 bytes, `ChatAddress.externalKey` its hex),
//!   never its node number; a direct message names its sender by key only when it came by PKC (the radio decrypted it
//!   with that key), so only such a message posts as a registered user or links a radio by its code. A direct message
//!   without PKC from the same node number is from no one: heard, not posted. A channel's message names its node, shown
//!   as the node's long name with its node number (`Ann (!a1b2c3d4)`), unverified ([`HelperNetwork`]'s node list).
//! - **Channels** are the radio's own, by index or name: a mapping's `ch:<name>` is the channel of that name on the
//!   radio (`ch:<index>` by its index; `ch:Public` the primary, index 0, unless one is named so). mr-moqui never sets a
//!   channel or handles its key: one not on the radio is logged and left out.
//! - **Delivery**: delivered is acknowledged; relayed (a neighbour passed it on, the recipient's acknowledgement did not
//!   come) counts as taken, since sending it again would most likely double it; failed is tried again, except for the
//!   reasons that will not change ([`final_reason`]); a radio with its queue full is a wait.
//! - **Airtime** by the radio's own share of the last hour it spent sending (`air_util_tx`), compared with the budget's
//!   share; between two reads each send is estimated from the preset ([`lora_of`]). The region and preset come by
//!   name: a region's frequency where it is known ([`frequency_of`]) gives its legal limit; else none is known and the
//!   default share is 1%.
//! - **Not offered**: key custody (the radio keeps its key), positions filed for users (a Meshtastic position is
//!   broadcast unsigned, so anyone could claim a registered radio's; the nodes heard with a position are on the Mesh
//!   radios map layer only, a registered one never), datagrams, the radio's clock and its position from here.

use std::any::Any;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use moqui_core::service::chat_bridge::BridgeInfo;
use moqui_mesh::airtime::LoraPreset;
use moqui_mesh::helper::network::{CommandSpawn, HelperArgs, HelperLaunch, HelperNetwork, Spawn};
use moqui_mesh::{
    AckModel, AirtimeSource, ChannelRef, ConnectOptions, MeshNetwork, NetworkId, NetworkTraits, NodeKey, RadioSettings,
};

use super::{Driver, HeardPosition, RadioDriver, RadioReport};
use crate::mesh::radio::{check_host, public_hosts_allowed, RadioRow, Reach};

/// The adapter's name.
pub const ADAPTER: &str = "meshtastic";
/// The bridges' type.
pub const BRIDGE_TYPE: &str = "CbtMeshtastic";
/// The registered addresses' network.
pub const NETWORK_ENUM: &str = "MnMeshtastic";
/// A radio's TCP port when its row gives none (the firmware's API port).
pub const DEFAULT_TCP_PORT: u16 = 4403;
/// The helper's program when `chat/mesh@helper-command` is empty.
pub const HELPER_COMMAND: &str = "mr-gpl-helper";
/// The helper's subcommand for this network.
const SUBCOMMAND: &str = "meshtastic";
/// The preset a radio's airtime is estimated with before it said its own (the firmware's default).
const PRESET_UNKNOWN: &str = "LONG_FAST";
/// A packet's bytes besides its text: the 16-byte header, the payload's own fields (port, flags) and, for a direct
/// message by PKC, its 12 bytes of tag and nonce, rounded up.
const PACKET_HEADER: usize = 16;
const PAYLOAD_OVERHEAD: usize = 6;
const PKC_OVERHEAD: usize = 12;

/// Its traits (the helper's limits, which it may lower in its hello): 200 bytes of text in a direct message and on a
/// channel, the sender named by its node rather than in the text; an acknowledgement for each direct message, 8 at
/// once, coming within the helper's 120 seconds (150 waited here); no key custody, no positions filed; airtime from
/// the radio's own share of the last hour.
pub const TRAITS: NetworkTraits = NetworkTraits {
    direct_text_max: 200,
    direct_text_max_late: 200,
    channel_text_max: 200,
    ack: AckModel::PerMessage { window: 8 },
    ack_wait: Duration::from_secs(150),
    channel_sender_in_text: false,
    custody: false,
    positions: false,
    airtime: AirtimeSource::RadioHourShare,
    signed_senders: false,
};

/// A radio running Meshtastic, through its helper.
pub struct MeshtasticDriver {
    /// A test's fake helper; the installed program otherwise.
    spawn: Option<Arc<dyn Spawn>>,
}

/// The driver, as [`super::all`] lists it.
pub static MESHTASTIC: MeshtasticDriver = MeshtasticDriver { spawn: None };

impl MeshtasticDriver {
    /// A driver whose radios start `spawn` in place of the installed helper (a test's fake).
    pub fn with_spawn(spawn: Arc<dyn Spawn>) -> MeshtasticDriver {
        MeshtasticDriver { spawn: Some(spawn) }
    }
}

/// The helper's program. With `chat/mesh@helper-command` empty or its default ([`HELPER_COMMAND`]): `mr-gpl-helper`
/// beside the server's own executable when it is there (`./moq build` puts it beside `moqui`), else the name, which the
/// spawn looks up on the `PATH`. Any other value is used as it is. It is a program (a name on the `PATH` or a path),
/// never a command line: nothing in it is read as an argument.
pub fn helper_command() -> String {
    let command = moqui_core::context::conf_env::setting("chat/mesh@helper-command");
    let exe = std::env::current_exe().ok();
    helper_program(&command, exe.as_deref())
}

/// [`helper_command`] for the configured value `command` and the server's executable `exe`.
fn helper_program(command: &str, exe: Option<&Path>) -> String {
    let command = command.trim();
    if !command.is_empty() && command != HELPER_COMMAND {
        return command.to_string();
    }
    let file = format!("{HELPER_COMMAND}{}", std::env::consts::EXE_SUFFIX);
    if let Some(beside) = exe.and_then(Path::parent).map(|dir| dir.join(file)) {
        if beside.is_file() {
            return beside.to_string_lossy().into_owned();
        }
    }
    HELPER_COMMAND.to_string()
}

/// The helper's arguments for the radio `row` names: the subcommand and its link (`--serial <path>`, a path that would
/// read as an option refused, as the helper takes no `--serial=<path>` form; `--tcp <address:port>`, a TCP host
/// checked local unless `chat/mesh@tcp-public-hosts` and given as the address checked); made again at each start.
///
/// # Errors
///
/// No way to reach it in the row, or a TCP host that is not local.
pub fn helper_args(row: &RadioRow) -> Result<(Vec<String>, String), String> {
    match &row.reach {
        Some(Reach::Serial(path)) => Ok((
            vec![SUBCOMMAND.to_string(), "--serial".to_string(), serial_path(path)?],
            format!("serial {path}"),
        )),
        Some(Reach::Tcp(host, port)) => {
            let port = if *port == 0 { DEFAULT_TCP_PORT } else { *port };
            let addresses = check_host(host, port, public_hosts_allowed())?;
            let address = addresses
                .first()
                .ok_or_else(|| format!("noHost: {host} has no address"))?;
            Ok((
                vec![SUBCOMMAND.to_string(), "--tcp".to_string(), address.to_string()],
                format!("tcp {host}:{port}"),
            ))
        }
        None => Err("noConnection: The radio has no serial path or TCP host".to_string()),
    }
}

/// A serial path as the helper's argument: never one that would read as an option.
fn serial_path(path: &str) -> Result<String, String> {
    let path = path.trim();
    if path.is_empty() || path.starts_with('-') {
        return Err(format!("badSerialPath: {path} is not a serial port's path"));
    }
    Ok(path.to_string())
}

impl Driver for MeshtasticDriver {
    fn network(&self) -> NetworkId {
        NetworkId::Meshtastic
    }

    /// The radio keeps its own clock from its clients and the mesh: none is set from here.
    fn takes_clock(&self) -> bool {
        false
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
        TRAITS
    }

    fn open(&self, row: &RadioRow, options: ConnectOptions) -> Result<Arc<dyn RadioDriver>, String> {
        // checked now, refused at once when it cannot be reached; made again at each start of the helper
        let (_, link) = helper_args(row)?;
        let reach = row.clone();
        let args: HelperArgs = Arc::new(move || helper_args(&reach).map(|(args, _)| args));
        let spawn = self.spawn.clone().unwrap_or_else(|| {
            Arc::new(CommandSpawn {
                program: helper_command(),
            })
        });
        let launch = HelperLaunch {
            spawn,
            args,
            network: NetworkId::Meshtastic,
            traits: TRAITS,
            link,
            client: ("mr-moqui".to_string(), env!("CARGO_PKG_VERSION").to_string()),
        };
        Ok(Arc::new(HelperNetwork::start(launch, options)))
    }
}

/// A modem preset's spreading factor, bandwidth and coding rate (its denominator), by its name.
pub fn lora_of(preset: &str) -> Option<(u8, u32, u8)> {
    Some(match preset.trim().to_ascii_uppercase().as_str() {
        "SHORT_TURBO" => (7, 500_000, 5),
        "SHORT_FAST" => (7, 250_000, 5),
        "SHORT_SLOW" => (8, 250_000, 5),
        "MEDIUM_FAST" => (9, 250_000, 5),
        "MEDIUM_SLOW" => (10, 250_000, 5),
        "LONG_FAST" => (11, 250_000, 5),
        "LONG_MODERATE" => (11, 125_000, 8),
        "LONG_SLOW" => (12, 125_000, 8),
        "VERY_LONG_SLOW" => (12, 62_500, 8),
        _ => return None,
    })
}

/// A region's frequency for the legal limit, kHz, where it is known: the frequency of the default primary channel on
/// it (*check on a radio*). EU_868 is the 869.4 to 869.65 MHz sub-band whatever the slot, so its limit is that band's.
/// Elsewhere none: the budget's default share (1%) holds.
pub fn frequency_of(region: &str) -> Option<u32> {
    Some(match region.trim().to_ascii_uppercase().as_str() {
        "US" => 906_875,
        "EU_868" => 869_525,
        "EU_433" => 433_875,
        _ => return None,
    })
}

/// A failed delivery's reason that sending again will not change: the message too large, refused as bad or not
/// allowed. Any other (no route, no acknowledgement in time, a key not known yet) is tried again.
pub fn final_reason(reason: &str) -> bool {
    matches!(
        reason.trim().to_ascii_uppercase().as_str(),
        "TOO_LARGE" | "BAD_REQUEST" | "NOT_AUTHORIZED"
    )
}

/// The preset a radio's airtime is estimated with: its own as it said it, else [`PRESET_UNKNOWN`]'s.
fn lora_preset(radio: &HelperNetwork) -> LoraPreset {
    let (sf, bandwidth, cr) = radio
        .status()
        .preset
        .as_deref()
        .and_then(lora_of)
        .or_else(|| lora_of(PRESET_UNKNOWN))
        .unwrap_or((11, 250_000, 5));
    // a 16-symbol preamble, an explicit header and a CRC, as the firmware sets up its radio
    LoraPreset::meshcore(sf, bandwidth, cr)
}

/// The channel of a mapping's external room id (`ch:<name>`, `ch:<index>`) among the radio's.
pub fn channel_of(channels: &[moqui_mesh::helper::proto::Channel], room: &str) -> Option<u32> {
    let wanted = room.strip_prefix("ch:").unwrap_or(room).trim();
    if let Some(found) = channels
        .iter()
        .find(|channel| channel.name.eq_ignore_ascii_case(wanted))
    {
        return Some(found.index);
    }
    if let Ok(index) = wanted.parse::<u32>() {
        return channels.iter().any(|channel| channel.index == index).then_some(index);
    }
    // the primary is the network's public channel
    (wanted.eq_ignore_ascii_case("public") && channels.iter().any(|channel| channel.index == 0)).then_some(0)
}

impl RadioDriver for HelperNetwork {
    /// Each mapping's channel found on the radio by name or index; mr-moqui never sets one (its key is the radio's).
    fn sync_channels(
        &self,
        bridge: &BridgeInfo,
        wanted: &[String],
        _before: &HashMap<String, ChannelRef>,
    ) -> HashMap<String, ChannelRef> {
        let channels = self.list_channels();
        let mut found = HashMap::new();
        for room in wanted {
            match channel_of(&channels, room).and_then(|index| u8::try_from(index).ok()) {
                Some(index) => {
                    found.insert(room.clone(), ChannelRef::Slot(index));
                }
                None => tracing::error!(
                    "Mesh radio of bridge {}: {room} is not a channel on the radio; a channel is set up on the radio with its own app (mr-moqui never handles its key)",
                    bridge.chat_bridge_id
                ),
            }
        }
        found
    }

    fn public_channel(&self) -> Option<ChannelRef> {
        Some(ChannelRef::Slot(0))
    }

    /// Its region and preset by name, as numbers where they are known (the transmit power is not said).
    fn preset(&self) -> Option<RadioSettings> {
        let status = self.status();
        if status.region.is_none() && status.preset.is_none() {
            return None;
        }
        let (spreading_factor, bandwidth_hz, coding_rate) =
            status.preset.as_deref().and_then(lora_of).unwrap_or((0, 0, 0));
        Some(RadioSettings {
            name: self.identity().map(|identity| identity.name).unwrap_or_default(),
            clock: None,
            frequency_khz: status.region.as_deref().and_then(frequency_of).unwrap_or(0),
            bandwidth_hz,
            spreading_factor,
            coding_rate,
            tx_power_dbm: 0,
        })
    }

    /// A PKC direct message: the header, the payload's fields, the text and the PKC tag.
    fn direct_airtime(&self, text: &str) -> Duration {
        lora_preset(self).time_on_air(PACKET_HEADER + PAYLOAD_OVERHEAD + PKC_OVERHEAD + text.len())
    }

    /// The radio adds nothing to a channel's text: its sender is in the packet's header.
    fn channel_airtime(&self, text: &str) -> Duration {
        lora_preset(self).time_on_air(PACKET_HEADER + PAYLOAD_OVERHEAD + text.len())
    }

    /// No running count: its share of the last hour instead ([`RadioDriver::radio_air_share`]).
    fn radio_airtime_secs(&self) -> Option<u32> {
        None
    }

    /// Its `air_util_tx`, with when the radio's metrics last changed: a figure read again unchanged is not new.
    fn radio_air_share(&self) -> Option<(f64, u64)> {
        let status = self.status();
        let share = status
            .metrics
            .and_then(|metrics| metrics.air_util_tx)
            .map(f64::from)
            .filter(|share| share.is_finite())?;
        Some((share, status.metrics_changes))
    }

    /// Not read: the radio's own position is set in its own app.
    fn advert_position(&self) -> Option<Option<(i32, i32)>> {
        None
    }

    /// Never filed for a user: a position is broadcast unsigned.
    fn heard_position(&self, _key: &NodeKey) -> Option<HeardPosition> {
        None
    }

    /// `Ann (!a1b2c3d4)`: the node's long name as the radio heard it, unverified, with its node number.
    fn node_label(&self, key: &NodeKey) -> String {
        let number = format!("!{}", key.to_hex());
        match self
            .node(key)
            .map(|node| node.name)
            .filter(|name| !name.trim().is_empty())
        {
            Some(name) => {
                let name: String = name.trim().chars().take(24).collect();
                format!("{name} ({number})")
            }
            None => number,
        }
    }

    fn not_delivered_final(&self, reason: &str) -> bool {
        final_reason(reason)
    }

    fn report(&self) -> Option<RadioReport> {
        let status = self.status();
        let metrics = status.metrics.clone().unwrap_or_default();
        Some(RadioReport {
            helper_found: Some(!status.not_installed),
            helper: status.helper.map(|(name, version)| format!("{name} {version}")),
            region: status.region,
            preset: status.preset,
            firmware: status.firmware,
            channel_util_pct: metrics.channel_utilization.map(f64::from),
            air_util_tx_pct: metrics.air_util_tx.map(f64::from),
        })
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
}

#[cfg(test)]
#[path = "meshtastic_tests.rs"]
mod tests;
