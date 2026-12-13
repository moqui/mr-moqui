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

use std::collections::HashMap;

use super::edge_s2s_wanted;
use crate::listeners::Wanted;

fn wanted(given: &[(&str, &str)]) -> Wanted<crate::xmpp::s2s::S2sBind, ()> {
    let settings: HashMap<String, String> = given
        .iter()
        .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
        .collect();
    let setting = |selector: &str| settings.get(selector).cloned().unwrap_or_default();
    edge_s2s_wanted(&setting, "the dialback secret")
}

#[test]
fn the_edge_nodes_federation_is_on_while_its_port_is_set_with_the_xmpp_servers_stream_settings() {
    assert!(matches!(wanted(&[]), Wanted::Off(why) if why.contains("edge@xmpp-s2s-port")));
    assert!(matches!(wanted(&[("edge@xmpp-s2s-port", "x")]), Wanted::Failed(why) if why.contains("not a port")));
    let Wanted::On { bind, .. } = wanted(&[
        ("edge@xmpp-s2s-port", "5269"),
        ("edge@xmpp-s2s-host", "127.0.0.1"),
        // the local node's own switch and port are not the edge node's
        ("xmpp-server@s2s-enabled", "false"),
        ("xmpp-server@s2s-port", "15269"),
        ("xmpp-server@s2s-through-edge", "true"),
        ("xmpp-server@s2s-rate", "7"),
        ("xmpp-server@s2s-hosts", "b.example=10.0.0.2:5269"),
    ]) else {
        panic!("on with a port");
    };
    assert_eq!(bind.listen, Some(("127.0.0.1".to_string(), 5269)));
    assert!(!bind.through_edge);
    assert_eq!(bind.rate, 7);
    assert_eq!(bind.hosts, [("b.example".to_string(), "10.0.0.2".to_string(), 5269)]);
}
