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

//! A room's bridges marking a mesh channel (plans/archive/Chat-Mesh.md CM16): `get#RoomBridges` says which kind of
//! channel a mapping is, so the room's label says it is shared with everyone who has the channel's secret.

use moqui_lib::object::Value;

use super::{bed, now, ok, row, text, BRIDGE};

#[test]
fn a_mesh_channel_mapping_is_marked_by_its_kind_and_no_other_mapping_is() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    let _authz = bed.ctx.disable_authz();
    row(
        &bed.facade,
        "moqui.chat.ChatBridge",
        &[
            ("chatBridgeId", text("NET1")),
            ("typeEnumId", text("CbtXmpp")),
            ("adapterName", text("xmpp")),
            ("name", text("XMPP")),
            ("statusId", text("CbsConnected")),
            ("createdDate", Value::I64(now())),
        ],
    );
    let mut rooms = Vec::new();
    for (n, (bridge, external)) in [
        (BRIDGE, "ch:Public"),
        (BRIDGE, "ch:#ops"),
        (BRIDGE, "ch:Ops"),
        ("NET1", "ops@rooms.example.test"),
    ]
    .into_iter()
    .enumerate()
    {
        let room = format!("LBL{n}");
        row(
            &bed.facade,
            "moqui.chat.ChatRoom",
            &[("chatRoomId", text(&room)), ("roomName", text(&room))],
        );
        row(
            &bed.facade,
            "moqui.chat.ChatRoomBridge",
            &[
                ("chatRoomBridgeId", text(&format!("MRB_LBL{n}"))),
                ("chatRoomId", text(&room)),
                ("chatBridgeId", text(bridge)),
                ("externalRoomId", text(external)),
                ("directionEnumId", text("CrbBoth")),
                ("fromDate", Value::I64(now())),
            ],
        );
        rooms.push(room);
    }
    let out = ok(
        "org.moqui.chat.ChatServices.get#RoomBridges",
        &[(
            "chatRoomIdList",
            Value::List(rooms.iter().map(|room| text(room)).collect()),
        )],
    );
    let map = moqui_lib::json::to_json(out.get("bridgeMap").unwrap_or(&Value::Null));
    let kind = |room: &str| map[room][0]["meshChannel"].clone();
    assert_eq!(kind("LBL0"), serde_json::json!("public"), "{map}");
    assert_eq!(kind("LBL1"), serde_json::json!("hashtag"));
    assert_eq!(kind("LBL2"), serde_json::json!("private"));
    assert_eq!(kind("LBL3"), serde_json::Value::Null);
}
