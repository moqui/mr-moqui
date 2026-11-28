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

use super::{protocol_of, SocketSlot};
use moqui_code::ws::MAX_SOCKETS_PER_USER;

#[test]
fn the_protocol_of_the_query() {
    assert_eq!(protocol_of(None), Ok(None));
    assert_eq!(protocol_of(Some("a=b")), Ok(None));
    assert_eq!(protocol_of(Some("a=b&protocol=1")), Ok(Some(1)));
    assert_eq!(protocol_of(Some("protocol=x")), Err(()));
}

#[test]
fn a_user_holds_at_most_the_socket_cap_and_a_closed_socket_gives_its_place_back() {
    let user = "agentws-cap-test";
    let mut held: Vec<SocketSlot> = (0..MAX_SOCKETS_PER_USER)
        .map(|_| SocketSlot::take(user).unwrap())
        .collect();
    assert!(SocketSlot::take(user).is_none());
    assert!(SocketSlot::take("agentws-cap-other").is_some());
    held.pop();
    assert!(SocketSlot::take(user).is_some());
}
