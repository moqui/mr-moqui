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

use std::time::{Duration, Instant};

use moqui_mesh::fake::{FakeMesh, FakeRadioConfig};
use moqui_mesh::link::TcpConnector;
use moqui_mesh::{AckModel, ConnectOptions, NetworkId};

use super::*;

#[test]
fn meshcore_is_built_in_and_meshtastic_is_not() {
    assert_eq!(
        by_network(NetworkId::MeshCore).map(|driver| driver.network()),
        Some(NetworkId::MeshCore)
    );
    assert!(by_network(NetworkId::Meshtastic).is_none());
    let networks: Vec<NetworkId> = all().iter().map(|driver| driver.network()).collect();
    assert_eq!(networks, vec![NetworkId::MeshCore]);
    assert_eq!(
        of_setting(&crate::account::RadioSetting::default()).network(),
        NetworkId::MeshCore
    );
}

#[test]
fn a_driver_opens_a_radio_of_its_network() {
    let mesh = FakeMesh::new();
    let radio = mesh.add(FakeRadioConfig::named("Pocket")).unwrap();
    let options = ConnectOptions {
        backoff_min: Duration::from_millis(50),
        ..ConnectOptions::default()
    };
    let opened = MeshCoreApp.open(Box::new(TcpConnector::new("127.0.0.1", radio.port())), options);
    let until = Instant::now() + Duration::from_secs(10);
    while !(opened.is_connected() && opened.identity().is_some()) {
        assert!(Instant::now() < until, "the radio did not connect");
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(opened.network(), NetworkId::MeshCore);
    assert_eq!(
        opened.identity().map(|identity| identity.name),
        Some("Pocket".to_string())
    );
    let traits = opened.traits();
    assert_eq!(traits.ack, AckModel::PerMessage { window: 8 });
    assert!(traits.custody);
    let status = opened.link_status();
    assert!(status.connected && status.link.starts_with("tcp "), "{status:?}");
}
