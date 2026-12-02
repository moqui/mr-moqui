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

use super::*;

#[test]
fn networks_have_one_name_each() {
    for network in NetworkId::ALL {
        assert_eq!(NetworkId::parse(network.name()), Some(network));
        assert_eq!(network.to_string(), network.name());
    }
    assert_eq!(NetworkId::parse("MeshCore"), None);
    assert_eq!(NetworkId::parse(""), None);
}

#[test]
fn an_address_carries_its_network() {
    let key = NodeKey(vec![0x1a, 0x2b, 0x3c]);
    let address = NodeAddress::new(NetworkId::MeshCore, key.clone());
    assert_eq!(address.to_string(), "meshcore:1a2b3c");
    assert_eq!(NodeAddress::parse("meshcore:1A2B3C"), Some(address.clone()));
    // the same bytes on another network are another node
    let other = NodeAddress::new(NetworkId::Meshtastic, key);
    assert_ne!(address, other);
    assert_eq!(NodeAddress::parse(&other.to_string()), Some(other));
    for bad in ["1a2b3c", "meshcore:", "meshcore:xyz", "meshcore:abc", "radio:1a2b", ""] {
        assert_eq!(NodeAddress::parse(bad), None, "{bad}");
    }
}

#[test]
fn hex_round_trips() {
    assert_eq!(hex(&[0, 0xff, 0x10]), "00ff10");
    assert_eq!(unhex(" 00FF10 "), Some(vec![0, 0xff, 0x10]));
    assert_eq!(unhex("0"), None);
    assert_eq!(unhex("zz"), None);
    assert_eq!(
        NodeKey::from_hex("abcd").map(|key| key.to_hex()),
        Some("abcd".to_string())
    );
}

#[test]
fn a_channel_is_written_as_its_slot_or_name() {
    assert_eq!(ChannelRef::Slot(3).to_string(), "3");
    assert_eq!(ChannelRef::Group("ops".into()).to_string(), "ops");
}

#[test]
fn meshcore_traits_are_its_limits() {
    let traits = crate::meshcore::TRAITS;
    assert_eq!(traits.direct_text_max, 160);
    assert_eq!(traits.direct_text_max_late, 158);
    assert_eq!(traits.channel_text_max, 160);
    assert_eq!(traits.answer_text_max(), 150);
    assert_eq!(traits.ack, AckModel::PerMessage { window: 8 });
    assert_eq!(traits.in_flight(), 8);
    assert!(traits.channel_sender_in_text && traits.custody && traits.positions);
    assert!(!traits.signed_senders);
    assert_eq!(traits.airtime, AirtimeSource::PresetEstimate);
}

#[test]
fn no_acknowledgement_means_no_window() {
    let traits = NetworkTraits {
        ack: AckModel::None,
        ..crate::meshcore::TRAITS
    };
    assert_eq!(traits.in_flight(), usize::MAX);
    let zero = NetworkTraits {
        ack: AckModel::PerMessage { window: 0 },
        ..crate::meshcore::TRAITS
    };
    assert_eq!(zero.in_flight(), 1, "at least one send at a time");
}

#[test]
fn busy_is_typed_and_says_why() {
    let busy = MeshError::Busy { in_flight: 8 };
    assert_eq!(
        busy.to_string(),
        "8 direct messages are waiting for their acknowledgement"
    );
    assert_ne!(busy, MeshError::Refused(busy.to_string()));
}

#[test]
fn a_private_key_is_never_printed() {
    let key = PrivateKey::from_slice(&[7; 64]);
    assert_eq!(format!("{key:?}"), "PrivateKey(<redacted>)");
    assert_eq!(key.expose(), &[7; 64]);
}

/// A network with only what the trait requires: the defaults answer for the rest.
struct Bare;

impl MeshNetwork for Bare {
    fn network(&self) -> NetworkId {
        NetworkId::Meshtastic
    }
    fn traits(&self) -> NetworkTraits {
        NetworkTraits {
            ack: AckModel::None,
            custody: false,
            positions: false,
            signed_senders: true,
            channel_sender_in_text: false,
            airtime: AirtimeSource::None,
            ..crate::meshcore::TRAITS
        }
    }
    fn identity(&self) -> Option<Identity> {
        None
    }
    fn is_connected(&self) -> bool {
        true
    }
    fn contacts(&self) -> Result<Vec<MeshContact>, MeshError> {
        Ok(vec![MeshContact {
            key: NodeKey(vec![1, 2]),
            name: "Ann".into(),
            kind: NodeKind::Person,
            hops: None,
            last_heard: None,
            position: None,
        }])
    }
    fn send_direct(&self, _: &NodeKey, _: &str, _: u32, _: u8) -> Result<DirectSend, MeshError> {
        Err(MeshError::NotConnected)
    }
    fn reset_route(&self, _: &NodeKey) -> Result<(), MeshError> {
        Ok(())
    }
    fn send_channel(&self, _: &ChannelRef, _: &str, _: u32) -> Result<(), MeshError> {
        Ok(())
    }
    fn send_data(&self, _: &ChannelRef, _: u32, _: &[u8]) -> Result<(), MeshError> {
        Err(MeshError::Unsupported)
    }
    fn next_event(&self, _: Duration) -> Option<MeshEvent> {
        None
    }
    fn fetch_waiting(&self) -> Result<Vec<MeshEvent>, MeshError> {
        Ok(Vec::new())
    }
    fn radio_state(&self) -> Result<RadioState, MeshError> {
        Err(MeshError::Unsupported)
    }
    fn radio_settings(&self) -> Result<RadioSettings, MeshError> {
        Err(MeshError::Unsupported)
    }
    fn set_clock(&self, _: u32) -> Result<(), MeshError> {
        Ok(())
    }
    fn set_name(&self, _: &str) -> Result<(), MeshError> {
        Ok(())
    }
    fn send_advert(&self, _: bool) -> Result<(), MeshError> {
        Ok(())
    }
}

#[test]
fn the_defaults_answer_for_what_a_network_leaves_out() {
    let bare: &dyn MeshNetwork = &Bare;
    // a node's name is never an identity: not even a contact's exact key resolves by default
    assert_eq!(bare.resolve_sender(&NodeKey(vec![1, 2])), Ok(SenderMatch::None));
    assert_eq!(bare.resolve_sender(&NodeKey(vec![1])), Ok(SenderMatch::None));
    assert_eq!(bare.keep_contact(&NodeKey(vec![9]), "x"), Ok(()));
    assert_eq!(bare.set_position(1.0, 2.0), Err(MeshError::Unsupported));
    assert!(matches!(bare.export_private_key(), Err(MeshError::Unsupported)));
    assert_eq!(
        bare.import_private_key(PrivateKey::from_slice(&[1; 32])),
        Err(MeshError::Unsupported)
    );
    let status = bare.link_status();
    assert!(status.connected && status.link.is_empty() && status.battery_mv.is_none());
}

#[test]
fn a_wrong_key_is_its_own_error() {
    assert_eq!(
        MeshError::InvalidKey.to_string(),
        "the key is not a private key of this radio's network"
    );
    assert!(!MeshError::InvalidKey.to_string().contains("refused"));
}
