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

//! The Meshtastic driver's own rules: where the helper is found and its arguments, presets and regions by name,
//! channels by name or index, the reasons a failed delivery is final. The radio's work is in ../tests/meshtastic.rs.

use moqui_mesh::helper::proto::Channel;

use super::*;
use crate::mesh::budget::{legal_limit_pct, Budget};

fn row(reach: Option<Reach>) -> RadioRow {
    RadioRow {
        mesh_radio_id: "MR1".into(),
        chat_bridge_id: "B1".into(),
        reach,
        strangers: false,
        budget: Budget::of(None, None, None, (None, None)),
        airtime_used: None,
    }
}

#[test]
fn the_helper_is_started_with_the_radios_link_and_a_tcp_host_by_the_address_checked() {
    let (args, link) = helper_args(&row(Some(Reach::Serial("/dev/ttyACM0".into())))).unwrap();
    assert_eq!(args, vec!["meshtastic", "--serial", "/dev/ttyACM0"]);
    // a path that would read as an option is refused
    let dashed = helper_args(&row(Some(Reach::Serial("--tcp".into()))));
    assert!(matches!(dashed, Err(error) if error.starts_with("badSerialPath")));
    assert_eq!(link, "serial /dev/ttyACM0");
    // the firmware's port when the row has none, and the address checked, never the name
    let (args, link) = helper_args(&row(Some(Reach::Tcp("localhost".into(), 0)))).unwrap();
    assert_eq!(args[..2], ["meshtastic", "--tcp"]);
    assert!(args[2] == "127.0.0.1:4403" || args[2] == "[::1]:4403", "{}", args[2]);
    assert_eq!(link, "tcp localhost:4403");
    // a host that is not local is refused, as a MeshCore radio's is
    let refused = helper_args(&row(Some(Reach::Tcp("8.8.8.8".into(), 4403))));
    assert!(matches!(refused, Err(error) if error.starts_with("publicHost")));
    assert!(matches!(helper_args(&row(None)), Err(error) if error.starts_with("noConnection")));
}

#[test]
fn the_helper_is_looked_for_beside_the_server_then_on_the_path_and_a_configured_one_used_as_it_is() {
    let dir = std::env::temp_dir().join(format!("moqui-helper-lookup-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join(format!("moqui{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&exe, b"").unwrap();
    // not beside the server: the name alone, which the spawn finds on the PATH
    assert_eq!(helper_program("", Some(&exe)), HELPER_COMMAND);
    assert_eq!(helper_program(HELPER_COMMAND, None), HELPER_COMMAND);
    // beside the server: that one, for the default and for an empty setting
    let beside = dir.join(format!("{HELPER_COMMAND}{}", std::env::consts::EXE_SUFFIX));
    std::fs::write(&beside, b"#!/bin/sh\n").unwrap();
    let found = beside.to_string_lossy().into_owned();
    assert_eq!(helper_program(HELPER_COMMAND, Some(&exe)), found);
    assert_eq!(helper_program("  ", Some(&exe)), found);
    // a configured program is used as it is, whether one is beside the server or not
    assert_eq!(
        helper_program("/opt/helper/mr-gpl-helper", Some(&exe)),
        "/opt/helper/mr-gpl-helper"
    );
    assert_eq!(helper_program(" other-helper ", Some(&exe)), "other-helper");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn a_preset_and_a_region_are_read_by_name_for_the_airtime_and_the_legal_limit() {
    assert_eq!(lora_of("LONG_FAST"), Some((11, 250_000, 5)));
    assert_eq!(lora_of("long_slow"), Some((12, 125_000, 8)));
    assert_eq!(lora_of("CUSTOM"), None);
    // EU_868 is the 10% sub-band whatever its slot
    let eu = frequency_of("EU_868").map(i64::from);
    assert_eq!(legal_limit_pct(eu, Some(250_000)), Some(10.0));
    // the US has no duty cycle known: the default share
    assert_eq!(legal_limit_pct(frequency_of("US").map(i64::from), Some(250_000)), None);
    assert_eq!(frequency_of("KR"), None);
    // a slower preset spends more of the air for the same text
    let fast = LoraPreset::meshcore(7, 250_000, 5).time_on_air(60);
    let slow = LoraPreset::meshcore(11, 250_000, 5).time_on_air(60);
    assert!(slow > fast * 8);
}

#[test]
fn a_mapping_names_a_channel_on_the_radio_by_name_or_index() {
    let channels = vec![
        Channel {
            index: 0,
            name: "LongFast".into(),
            role: Some("primary".into()),
        },
        Channel {
            index: 2,
            name: "Ops".into(),
            role: Some("secondary".into()),
        },
    ];
    assert_eq!(channel_of(&channels, "ch:ops"), Some(2));
    assert_eq!(channel_of(&channels, "ch:2"), Some(2));
    assert_eq!(channel_of(&channels, "ch:LongFast"), Some(0));
    // the primary is the public channel, unless one is named so
    assert_eq!(channel_of(&channels, "ch:Public"), Some(0));
    assert_eq!(channel_of(&channels, "ch:5"), None);
    assert_eq!(channel_of(&channels, "ch:#elsewhere"), None);
}

#[test]
fn only_a_reason_that_will_not_change_fails_a_delivery() {
    assert!(final_reason("TOO_LARGE"));
    assert!(final_reason("not_authorized"));
    for again in [
        "MAX_RETRANSMIT",
        "NO_ROUTE",
        "no acknowledgement in time",
        "PKI_UNKNOWN_PUBKEY",
    ] {
        assert!(!final_reason(again), "{again}");
    }
}
