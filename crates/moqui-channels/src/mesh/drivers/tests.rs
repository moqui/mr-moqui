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

use std::collections::HashSet;
use std::time::Duration;

use moqui_mesh::{AckModel, NetworkId};

use super::*;
use crate::mesh::radio::RadioRow;

#[test]
fn meshcore_is_found_by_each_of_its_names() {
    let driver = by_bridge_type("CbtMeshCore").expect("the MeshCore driver");
    assert_eq!(driver.network(), NetworkId::MeshCore);
    assert_eq!(driver.adapter(), "meshcore");
    assert_eq!(driver.network_enum(), "MnMeshCore");
    assert_eq!(by_adapter("meshcore").map(Driver::bridge_type), Some("CbtMeshCore"));
    assert_eq!(by_network(NetworkId::MeshCore).map(Driver::adapter), Some("meshcore"));
    // the adapter's own names are the driver's
    assert_eq!(crate::mesh::ADAPTER, driver.adapter());
}

#[test]
fn a_network_not_built_in_has_no_driver() {
    assert!(by_bridge_type("CbtSms").is_none());
    assert!(by_adapter("sms").is_none());
}

#[test]
fn a_radio_running_meshtastic_is_found_by_each_of_its_names() {
    let driver = by_bridge_type("CbtMeshtastic").expect("the Meshtastic driver");
    assert_eq!(driver.network(), NetworkId::Meshtastic);
    assert_eq!(driver.adapter(), "meshtastic");
    assert_eq!(driver.network_enum(), "MnMeshtastic");
    assert_eq!(by_adapter("meshtastic").map(Driver::bridge_type), Some("CbtMeshtastic"));
    assert_eq!(
        by_network(NetworkId::Meshtastic).map(Driver::adapter),
        Some("meshtastic")
    );
    let traits = driver.traits();
    // the helper's limits, its acknowledgement after its own 120 seconds, a sender named by its node
    assert_eq!(
        (traits.direct_text_max, traits.channel_text_max, traits.in_flight()),
        (200, 200, 8)
    );
    assert!(traits.ack_wait > Duration::from_secs(120));
    assert!(!traits.channel_sender_in_text && !traits.custody && !traits.positions);
    assert_eq!(traits.airtime, moqui_mesh::AirtimeSource::RadioHourShare);
}

#[test]
fn every_driver_has_names_of_its_own() {
    let mut adapters = HashSet::new();
    let mut types = HashSet::new();
    let mut networks = HashSet::new();
    let mut enums = HashSet::new();
    for driver in all() {
        assert!(adapters.insert(driver.adapter()), "{}", driver.adapter());
        assert!(types.insert(driver.bridge_type()), "{}", driver.bridge_type());
        assert!(networks.insert(driver.network()), "{}", driver.network());
        assert!(enums.insert(driver.network_enum()), "{}", driver.network_enum());
        // a network's traits leave room for what the adapter adds to a text
        let traits = driver.traits();
        assert!(traits.direct_text_max_late <= traits.direct_text_max);
        assert!(traits.answer_text_max() > 0 && traits.answer_text_max() < traits.direct_text_max);
        if let AckModel::PerMessage { window } = traits.ack {
            assert!(window > 0);
        }
    }
}

#[test]
fn meshcore_traits_are_the_adapters_limits() {
    let traits = by_network(NetworkId::MeshCore).unwrap().traits();
    assert_eq!(traits.direct_text_max, crate::mesh::fit::DIRECT_MAX);
    assert_eq!(traits.direct_text_max_late, crate::mesh::fit::DIRECT_MAX_LATE);
    assert_eq!(traits.answer_text_max(), crate::mesh::TEXT_MAX as usize);
    assert_eq!(traits.in_flight(), 8);
}

#[test]
fn only_a_network_whose_radios_take_the_servers_clock_has_it_set() {
    assert!(by_network(NetworkId::MeshCore).unwrap().takes_clock());
    assert!(!by_network(NetworkId::Meshtastic).unwrap().takes_clock());
}

#[test]
fn a_row_with_no_way_to_its_radio_is_not_opened() {
    let row = RadioRow {
        mesh_radio_id: "MR1".into(),
        chat_bridge_id: "B1".into(),
        reach: None,
        strangers: false,
        budget: crate::mesh::budget::Budget::of(None, None, None, (None, None)),
        airtime_used: None,
        last_frame: None,
    };
    let opened = meshcore::MESHCORE.open(&row, ConnectOptions::default());
    assert!(matches!(opened, Err(error) if error.starts_with("noConnection")));
}

#[test]
fn a_channel_sender_comes_from_the_text_or_from_the_node() {
    use crate::mesh::inbound::channel_sender;
    use moqui_mesh::NodeKey;
    let meshcore = by_network(NetworkId::MeshCore).unwrap().traits();
    fn said(traits: moqui_mesh::NetworkTraits, from: Option<&NodeKey>, text: &str) -> (String, String) {
        channel_sender(&traits, from, text)
    }
    // MeshCore: the sending radio puts the name in the text, which nothing verifies
    assert_eq!(
        said(meshcore, None, "Ann: on my way"),
        ("Ann".into(), "on my way".into())
    );
    assert_eq!(
        said(meshcore, None, "no colon here"),
        ("unknown".into(), "no colon here".into())
    );
    let long = format!("{}: x", "n".repeat(33));
    assert_eq!(said(meshcore, None, &long).0, "unknown");
    // a network that names the sending node: the text is all said, the name the node's address
    let named = moqui_mesh::NetworkTraits {
        channel_sender_in_text: false,
        ..meshcore
    };
    let node = NodeKey(vec![0x0a, 0x1b]);
    assert_eq!(said(named, Some(&node), "Ann: hi"), ("0a1b".into(), "Ann: hi".into()));
    assert_eq!(said(named, None, "hi"), ("unknown".into(), "hi".into()));
}

/// A network that keeps the trait's defaults: it names a node (a node number) but authenticates no sender by name.
struct NodeNumbers;

impl moqui_mesh::MeshNetwork for NodeNumbers {
    fn network(&self) -> NetworkId {
        NetworkId::Meshtastic
    }
    fn traits(&self) -> moqui_mesh::NetworkTraits {
        moqui_mesh::meshcore::TRAITS
    }
    fn identity(&self) -> Option<moqui_mesh::Identity> {
        None
    }
    fn is_connected(&self) -> bool {
        true
    }
    /// A registered user's radio among the contacts, by the very bytes its messages name it by.
    fn contacts(&self) -> Result<Vec<moqui_mesh::MeshContact>, moqui_mesh::MeshError> {
        Ok(vec![moqui_mesh::MeshContact {
            key: moqui_mesh::NodeKey(vec![0xa1, 0xb2, 0xc3, 0xd4]),
            name: "Ann".into(),
            kind: moqui_mesh::NodeKind::Person,
            hops: None,
            last_heard: None,
            position: None,
        }])
    }
    fn send_direct(
        &self,
        _: &moqui_mesh::NodeKey,
        _: &str,
        _: u32,
        _: u8,
    ) -> Result<moqui_mesh::DirectSend, moqui_mesh::MeshError> {
        Err(moqui_mesh::MeshError::Unsupported)
    }
    fn reset_route(&self, _: &moqui_mesh::NodeKey) -> Result<(), moqui_mesh::MeshError> {
        Ok(())
    }
    fn send_channel(&self, _: &moqui_mesh::ChannelRef, _: &str, _: u32) -> Result<(), moqui_mesh::MeshError> {
        Ok(())
    }
    fn send_data(&self, _: &moqui_mesh::ChannelRef, _: u32, _: &[u8]) -> Result<(), moqui_mesh::MeshError> {
        Ok(())
    }
    fn next_event(&self, _: std::time::Duration) -> Option<moqui_mesh::MeshEvent> {
        None
    }
    fn fetch_waiting(&self) -> Result<Vec<moqui_mesh::MeshEvent>, moqui_mesh::MeshError> {
        Ok(Vec::new())
    }
    fn radio_state(&self) -> Result<moqui_mesh::RadioState, moqui_mesh::MeshError> {
        Err(moqui_mesh::MeshError::Unsupported)
    }
    fn radio_settings(&self) -> Result<moqui_mesh::RadioSettings, moqui_mesh::MeshError> {
        Err(moqui_mesh::MeshError::Unsupported)
    }
    fn set_clock(&self, _: u32) -> Result<(), moqui_mesh::MeshError> {
        Ok(())
    }
    fn set_name(&self, _: &str) -> Result<(), moqui_mesh::MeshError> {
        Ok(())
    }
    fn send_advert(&self, _: bool) -> Result<(), moqui_mesh::MeshError> {
        Ok(())
    }
}

#[test]
fn a_node_name_without_an_authenticated_key_is_no_one() {
    use crate::mesh::inbound::sender_of;
    use moqui_mesh::{NodeKey, SenderMatch};
    let ann = NodeKey(vec![0xa1, 0xb2, 0xc3, 0xd4]);
    // the node number of a registered user's radio, with no key the network authenticated: no one, never posted as
    // the user (plans/archive/Chat-Mesh.md §4.9)
    assert_eq!(sender_of(&NodeNumbers, &ann, None), Ok(SenderMatch::None));
    // a key the network authenticated with the message (a PKC message's): the sender, named as the radio knows it
    assert_eq!(
        sender_of(&NodeNumbers, &NodeKey(vec![1]), Some(&ann)),
        Ok(SenderMatch::One {
            key: ann.clone(),
            name: "Ann".into()
        })
    );
    let stranger = NodeKey(vec![0xee; 32]);
    assert_eq!(
        sender_of(&NodeNumbers, &ann, Some(&stranger)),
        Ok(SenderMatch::One {
            key: stranger.clone(),
            name: stranger.to_hex()
        })
    );
}
