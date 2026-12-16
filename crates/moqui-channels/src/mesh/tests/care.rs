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

//! A radio's custody, health and positions against the fake radios (plans/archive/Chat-Mesh.md §4.11, §4.12, CM8): the
//! key kept, sealed, across a replaced radio, which keeps its registered addresses; a radio that stops answering
//! failing its readiness check and passing it again once back; an address's advert position filed for a share that
//! takes it and not for one that does not; the Mesh radios map layer for a bridge administrator only. Not a radio: a
//! real unplug and a real replacement stay open (docs/interfaces/Chat-Mesh.md).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use moqui_lib::object::{to_plain_string, Value};
use moqui_mesh::fake::FakeRadioConfig;
use moqui_mesh::meshcore::{AdvertType, Contact, PublicKey};

use super::{bed, key_of, login, ok, text, Bed, RADIO_ID, WAIT};
use crate::mesh::radio::RADIO_STATE;

const CARE: &str = "org.moqui.chat.MeshRadioServices";

fn radio_field(bed: &Bed, field: &str) -> String {
    bed.field(RADIO_STATE, "meshRadioId", RADIO_ID, field)
}

/// The key request done as the session's step does it every few seconds, now; its outcome.
fn key_done(bed: &Bed) -> String {
    bed.step();
    {
        let _authz = bed.ctx.disable_authz();
        let mut session = bed.session.borrow_mut();
        crate::mesh::custody::step(session.as_mut().expect("an open session"), &bed.facade);
    }
    assert!(
        radio_field(bed, "keyRequestJson").is_empty(),
        "the request was done and cleared"
    );
    radio_field(bed, "keyResultText")
}

/// `user` signed in just now (a password login's mark): the key's services need a recent sign-in.
fn signed_in_now(user: &str) {
    login(user);
    moqui_core::user::session::set_session_attribute(
        "moquiLastAuth",
        Some(&format!("{} {user}", jiff::Timestamp::now().as_millisecond())),
    );
}

/// The errors a key service left, its reason code, as `user` with a recent sign-in.
fn key_refused(service: &str, user: &str) -> (String, String) {
    signed_in_now(user);
    let parameters: BTreeMap<String, Value> = [("meshRadioId".to_string(), text(RADIO_ID))].into();
    let out = moqui_core::service::call::sync(&format!("{CARE}.{service}"), &parameters).unwrap();
    let reason = out.get("reasonCode").map(to_plain_string).unwrap_or_default();
    (reason, super::errors())
}

/// A key request as an administrator's service writes it, `age_ms` old, for the radio of `expect`.
fn ask_directly(bed: &Bed, op: &str, age_ms: i64, expect: &str) {
    let at = jiff::Timestamp::now().as_millisecond() - age_ms;
    bed.set_radio(&[(
        "keyRequestJson",
        text(&serde_json::json!({"op": op, "at": at, "expectKey": expect}).to_string()),
    )]);
}

/// A user's grant of `permission` through a group of their own (bed.grant is alice's).
fn grant_to(bed: &Bed, user: &str, permission: &str) {
    let group = format!("G_{user}_{permission}");
    let fields: [(&str, Vec<(&str, Value)>); 3] = [
        ("moqui.security.UserGroup", vec![("userGroupId", text(&group))]),
        (
            "moqui.security.UserGroupPermission",
            vec![
                ("userGroupId", text(&group)),
                ("userPermissionId", text(permission)),
                ("fromDate", Value::I64(0)),
            ],
        ),
        (
            "moqui.security.UserGroupMember",
            vec![
                ("userGroupId", text(&group)),
                ("userId", text(user)),
                ("fromDate", Value::I64(0)),
            ],
        ),
    ];
    for (entity, fields) in fields {
        super::row(&bed.facade, entity, &fields);
    }
}

/// A keyring of its own, on a scratch seal.
fn keeper() -> (Arc<moqui_core::seal::Keeper>, std::path::PathBuf) {
    let dir = std::env::temp_dir().join(format!(
        "moqui-mesh-custody-{}-{}",
        std::process::id(),
        jiff::Timestamp::now().as_nanosecond()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let keeper = moqui_core::seal::Keeper::open(
        &moqui_core::seal::file::path_in(&dir),
        moqui_core::seal::SealConf::with_purpose("dev"),
    )
    .unwrap();
    keeper.start(moqui_core::seal::Mode::Unattended).unwrap();
    (Arc::new(keeper), dir)
}

#[test]
fn a_replaced_radio_is_given_the_kept_key_and_its_addresses_still_post() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    bed.say("follow ops");
    assert_eq!(bed.heard(), vec!["1 Ops"]);
    bed.grant("ChatBridgeAdmin");
    let old_key = key_of(&bed.hq).to_hex();
    // the sealed permission, then a recent sign-in, before anything is asked of the radio
    login("alice");
    assert_eq!(key_refused("keep#RadioKey", "alice").0, "notAllowed");
    bed.grant("MESH_RADIO_KEY");
    // an internal login is no recent sign-in
    login("alice");
    moqui_core::user::session::set_session_attribute("moquiLastAuth", None);
    let parameters: BTreeMap<String, Value> = [("meshRadioId".to_string(), text(RADIO_ID))].into();
    let out = moqui_core::service::call::sync(&format!("{CARE}.keep#RadioKey"), &parameters).unwrap();
    super::errors();
    assert_eq!(out_reason(&out), "reauthRequired");
    assert!(radio_field(&bed, "keyRequestJson").is_empty());

    // never over a link another machine could read: a TCP radio by name (even this one's) or on another host
    bed.set_radio(&[("tcpHost", text("localhost"))]);
    assert_eq!(key_refused("keep#RadioKey", "alice").0, "unsafeLink");
    // and the node checks it again, whatever was asked
    ask_directly(&bed, "keep", 0, &old_key);
    assert!(key_done(&bed).contains("not encrypted"));
    bed.set_radio(&[("tcpHost", text("127.0.0.1"))]);
    // a request that waited past its life, or for another radio than the one attached, is not done
    ask_directly(&bed, "keep", 3 * 60_000, &old_key);
    assert!(key_done(&bed).contains("expired"));
    ask_directly(&bed, "keep", 0, &"ab".repeat(32));
    assert!(key_done(&bed).contains("another radio is attached"));
    // the row switched to USB while this session still holds the TCP link: not over the old link
    bed.set_radio(&[("connectionKind", text("serial")), ("serialPath", text("/dev/ttyACM9"))]);
    ask_directly(&bed, "keep", 0, &old_key);
    assert!(key_done(&bed).contains("connection was changed"));
    bed.set_radio(&[("connectionKind", text("tcp")), ("serialPath", Value::Null)]);
    // a pending request is withdrawn by a delete of the kept key: its outcome is never written over the delete
    ask_directly(&bed, "keep", 0, &old_key);
    signed_in_now("alice");
    ok(&format!("{CARE}.forget#RadioKey"), &[("meshRadioId", text(RADIO_ID))]);
    assert!(radio_field(&bed, "keyRequestJson").is_empty());

    // with no keyring (a server with no seal) nothing is kept, and it says so
    signed_in_now("alice");
    ok(&format!("{CARE}.keep#RadioKey"), &[("meshRadioId", text(RADIO_ID))]);
    assert!(
        key_done(&bed).contains("no keyring"),
        "{}",
        radio_field(&bed, "keyResultText")
    );
    assert!(radio_field(&bed, "keySealed").is_empty());

    let (keeper, dir) = keeper();
    moqui_core::seal::keyring::with_test_ring(Arc::clone(&keeper), bed.facade.clone(), || {
        // kept: sealed on the row, never the key itself
        signed_in_now("alice");
        ok(&format!("{CARE}.keep#RadioKey"), &[("meshRadioId", text(RADIO_ID))]);
        let kept = key_done(&bed);
        assert!(kept.starts_with("Kept, sealed"), "{kept}");
        let sealed = radio_field(&bed, "keySealed");
        let private_hex: String = bed.hq.private_key().iter().map(|byte| format!("{byte:02x}")).collect();
        assert!(
            !sealed.is_empty() && !sealed.contains(&private_hex),
            "sealed, not in the clear"
        );
        assert!(!kept.contains(&private_hex[..16]));
        assert_eq!(radio_field(&bed, "keyPublicKey"), old_key);
        // bound to its radio: a copy into another radio's row does not open
        assert!(crate::mesh::custody::open("MR2", &sealed).is_err());
        let (opened, active) = crate::mesh::custody::open(RADIO_ID, &sealed).unwrap().unwrap();
        assert!(active);
        assert_eq!(opened.expose(), &bed.hq.private_key());
        // a rotation of mesh-radio-key: sealed again under the new version at the session's next refresh
        moqui_core::seal::keyring::rotate(&keeper, &bed.facade, moqui_core::seal::keyring::MESH_RADIO_KEY, false)
            .unwrap();
        assert!(!crate::mesh::custody::open(RADIO_ID, &sealed).unwrap().unwrap().1);
        {
            let _authz = bed.ctx.disable_authz();
            bed.session.borrow_mut().as_mut().unwrap().refresh(&bed.facade);
        }
        let resealed = radio_field(&bed, "keySealed");
        assert_ne!(resealed, sealed);
        assert!(crate::mesh::custody::open(RADIO_ID, &resealed).unwrap().unwrap().1);

        // the radio dies; a new one is attached where it was
        bed.close();
        bed.hq.power_off();
        let replacement = bed.mesh.add(FakeRadioConfig::named("Spare")).unwrap();
        assert_ne!(key_of(&replacement).to_hex(), old_key);
        bed.set_radio(&[
            ("tcpPort", Value::I64(i64::from(replacement.port()))),
            ("statusId", text("MrsNotConnected")),
        ]);
        bed.open();
        assert_eq!(radio_field(&bed, "publicKey"), key_of(&replacement).to_hex());
        // the old radio's kept key is not overwritten by keeping the replacement's: deleted first
        assert_eq!(key_refused("keep#RadioKey", "alice").0, "otherKeyKept");
        ask_directly(&bed, "keep", 0, &key_of(&replacement).to_hex());
        assert!(key_done(&bed).contains("another radio is kept"));
        assert_eq!(radio_field(&bed, "keyPublicKey"), old_key);
        // a give asked for this radio is not done on another attached meanwhile
        ask_directly(&bed, "give", 0, &old_key);
        assert!(key_done(&bed).contains("another radio is attached"));

        // given the kept key, it is the old radio again, and holds the registered address as a contact
        signed_in_now("alice");
        ok(&format!("{CARE}.give#RadioKey"), &[("meshRadioId", text(RADIO_ID))]);
        let given = key_done(&bed);
        assert!(given.starts_with("Given"), "{given}");
        assert_eq!(key_of(&replacement).to_hex(), old_key);
        assert_eq!(radio_field(&bed, "publicKey"), old_key);
        assert!(replacement
            .contacts()
            .iter()
            .any(|contact| contact.key == bed.ann.public_key()));
        assert!(!radio_field(&bed, "keyGivenDate").is_empty());
        // given again: it has that key already
        signed_in_now("alice");
        ok(&format!("{CARE}.give#RadioKey"), &[("meshRadioId", text(RADIO_ID))]);
        assert!(key_done(&bed).contains("already"));
    });
    let _ = std::fs::remove_dir_all(&dir);

    // Ann's radio still reaches the server's address, and still posts as alice
    bed.say("1 still here");
    assert_eq!(
        bed.messages(&bed.room).last().cloned(),
        Some(("alice".to_string(), "still here".to_string()))
    );
}

fn out_reason(out: &BTreeMap<String, Value>) -> String {
    out.get("reasonCode").map(to_plain_string).unwrap_or_default()
}

/// The readiness check's (state, reason) for the bridge's radio, as `user`.
fn readiness(user: &str) -> Result<(String, String, String), String> {
    login(user);
    let parameters: BTreeMap<String, Value> = [("providerKey".to_string(), text("chat.meshRadios"))].into();
    let out = moqui_core::service::call::sync(&format!("{CARE}.check#RadioReadiness"), &parameters)
        .map_err(|error| error.to_string())?;
    let errors = super::errors();
    if !errors.is_empty() {
        return Err(errors);
    }
    let checks = moqui_lib::json::to_json(out.get("checks").unwrap_or(&Value::Null));
    let check = checks
        .as_array()
        .and_then(|list| list.first())
        .cloned()
        .unwrap_or_default();
    let word = |key: &str| {
        check
            .get(key)
            .and_then(|value| value.as_str())
            .unwrap_or_default()
            .to_string()
    };
    Ok((word("state"), word("reasonCode"), word("message")))
}

/// Steps the session until the radio's row says `status`.
fn step_until_status(bed: &Bed, status: &str) {
    let until = Instant::now() + WAIT;
    while radio_field(bed, "statusId") != status {
        assert!(Instant::now() < until, "the radio's row says {status}");
        bed.step();
    }
}

#[test]
fn a_radio_that_stops_answering_fails_its_check_until_it_is_back() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.grant("ChatBridgeAdmin");
    // the session put its radio on the node's gauges
    assert_eq!(crate::mesh::health::gauged(), 1);
    let (state, reason, message) = readiness("alice").unwrap();
    assert_eq!((state.as_str(), reason.as_str()), ("ready", ""), "{message}");
    assert!(message.contains("not acknowledged"), "{message}");
    // someone with neither ChatBridgeAdmin nor ADMIN_CONNECTION_VIEW is refused
    assert!(readiness("bob").unwrap_err().contains("PERMISSION_DENIED"));

    // unplugged: the link goes, and the radio answers nothing on the next one
    bed.hq.set_silent(true);
    bed.hq.drop_client();
    step_until_status(&bed, "MrsNotConnected");
    assert!(!radio_field(&bed, "downSinceDate").is_empty(), "when it went down");
    assert_eq!(readiness("alice").unwrap().1, "RADIO_CONNECTING");
    // two minutes on, still down: the check fails, by when it first went down (a link that comes back and drops again
    // writes its status each time, which does not make it connecting again)
    let past = moqui_core::user::stamp_value(jiff::Timestamp::now().as_millisecond() - 3 * 60_000);
    bed.set_radio(&[
        ("downSinceDate", past.clone()),
        (
            "lastStatusDate",
            moqui_core::user::stamp_value(jiff::Timestamp::now().as_millisecond()),
        ),
    ]);
    let (state, reason, _) = readiness("alice").unwrap();
    assert_eq!((state.as_str(), reason.as_str()), ("failed", "RADIO_DOWN"));
    // a room on it says its radio is waiting
    let room = bed.room.clone();
    {
        let _authz = bed.ctx.disable_authz();
        ok(
            "org.moqui.chat.ChatBridgeServices.store#RoomBridge",
            &[
                ("chatRoomId", text(&room)),
                ("chatBridgeId", text(super::BRIDGE)),
                ("externalRoomId", text("ch:Public")),
            ],
        );
    }
    let bridges = ok(
        "org.moqui.chat.ChatServices.get#RoomBridges",
        &[("chatRoomIdList", Value::List(vec![text(&room)]))],
    );
    let map = moqui_lib::json::to_json(bridges.get("bridgeMap").unwrap_or(&Value::Null));
    assert_eq!(map[&room][0]["radioWaiting"], serde_json::json!(true), "{map}");

    // back after one long outage (its first drop ten minutes ago): no longer taken as losing its link
    let long_ago = moqui_core::user::stamp_value(jiff::Timestamp::now().as_millisecond() - 10 * 60_000);
    bed.set_radio(&[("downSinceDate", long_ago)]);
    bed.hq.set_silent(false);
    step_until_status(&bed, "MrsConnected");
    assert!(radio_field(&bed, "downSinceDate").is_empty(), "one long outage, over");
    // back, but down again and again for five minutes: unstable, until it stays up two minutes
    let longer = moqui_core::user::stamp_value(jiff::Timestamp::now().as_millisecond() - 6 * 60_000);
    bed.set_radio(&[("downSinceDate", longer)]);
    assert_eq!(readiness("alice").unwrap().1, "RADIO_UNSTABLE");
    {
        let _authz = bed.ctx.disable_authz();
        let mut session = bed.session.borrow_mut();
        let session = session.as_mut().unwrap();
        session.up_since = Instant::now().checked_sub(Duration::from_secs(150));
        session.refresh(&bed.facade);
    }
    assert!(radio_field(&bed, "downSinceDate").is_empty());
    assert_eq!(readiness("alice").unwrap().0, "ready");
    // connected, but nothing from its node for minutes: it may have stopped
    bed.set_radio(&[("lastFrameDate", past.clone()), ("airtimeDate", past)]);
    assert_eq!(readiness("alice").unwrap().1, "RADIO_SILENT");
}

/// The latest position of share `share_id`, if any: (latitude, longitude, source).
fn latest(bed: &Bed, share_id: &str) -> Option<(f64, f64, String)> {
    let _authz = bed.ctx.disable_authz();
    let row = bed
        .facade
        .find("moqui.maps.LocationLatest")
        .unwrap()
        .eq("locationShareId", text(share_id))
        .one()
        .unwrap()?;
    let get = |field: &str| row.get(field).map(to_plain_string).unwrap_or_default();
    Some((
        get("latitude").parse().unwrap_or(0.0),
        get("longitude").parse().unwrap_or(0.0),
        get("positionSource"),
    ))
}

/// alice's share with bob, taking the mesh's positions or not, as create#Share writes it (its owner lock is a
/// transaction of its own, which the in-memory facade does not hold).
fn share(bed: &Bed, id: &str, take_mesh: bool) -> String {
    let now = jiff::Timestamp::now().as_millisecond();
    super::row(
        &bed.facade,
        "moqui.maps.LocationShare",
        &[
            ("locationShareId", text(id)),
            ("ownerUserId", text("alice")),
            ("label", text("Alice")),
            ("fromDate", moqui_core::user::stamp_value(now)),
            ("thruDate", moqui_core::user::stamp_value(now + 3_600_000)),
            ("precisionEnumId", text("LspExact")),
            ("keepTrail", text("N")),
            ("takeXmppLocation", text("N")),
            ("takeMeshLocation", text(if take_mesh { "Y" } else { "N" })),
            ("audienceVersion", Value::I64(1)),
        ],
    );
    super::row(
        &bed.facade,
        "moqui.maps.LocationShareAudience",
        &[
            ("locationShareId", text(id)),
            ("audienceSeqId", text("01")),
            ("audienceTypeEnumId", text("LsaUser")),
            ("userId", text("bob")),
            ("fromDate", moqui_core::user::stamp_value(now)),
        ],
    );
    id.to_string()
}

#[test]
fn an_address_advert_position_is_filed_only_for_a_share_that_takes_it() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    let taking = share(&bed, "LS1", true);
    let other = share(&bed, "LS2", false);
    // an advert's time is in whole seconds: one from after the shares began
    std::thread::sleep(Duration::from_millis(1100));
    bed.ann.set_position(45.5, -111.25);
    // over a link that is not trusted (a TCP radio by name) nothing is filed: anyone there could inject a position
    bed.set_radio(&[("tcpHost", text("localhost"))]);
    bed.ann.advertise();
    let until = Instant::now() + Duration::from_millis(600);
    while Instant::now() < until {
        bed.step();
    }
    assert!(latest(&bed, &taking).is_none(), "nothing from an untrusted link");
    bed.set_radio(&[("tcpHost", text("127.0.0.1"))]);
    std::thread::sleep(Duration::from_millis(1100));
    bed.ann.advertise();
    let until = Instant::now() + WAIT;
    while latest(&bed, &taking).is_none() {
        assert!(Instant::now() < until, "the advert's position was filed");
        bed.step();
    }
    let (lat, lon, source) = latest(&bed, &taking).unwrap();
    assert!((lat - 45.5).abs() < 1e-6 && (lon + 111.25).abs() < 1e-6);
    assert_eq!(source, "mesh");
    assert!(
        latest(&bed, &other).is_none(),
        "a share that does not take the mesh's position"
    );
    // the owner sees where it came from
    login("alice");
    let mine = ok("org.moqui.maps.LocationServices.find#MyShares", &[]);
    let list = moqui_lib::json::to_json(mine.get("shareList").unwrap_or(&Value::Null));
    let row = list
        .as_array()
        .into_iter()
        .flatten()
        .find(|row| row["shareId"] == serde_json::json!(taking))
        .cloned()
        .unwrap_or_default();
    assert_eq!(row["lastSource"], serde_json::json!("mesh"), "{list}");

    // a person's position goes out on the mesh only by their own choice: an administrator may turn it off, never on
    let address = bed.field(
        "moqui.chat.ChatAddress",
        "externalKey",
        &key_of(&bed.ann).to_hex(),
        "chatAddressId",
    );
    let store = |user: &str, on: bool| {
        login(user);
        let parameters: BTreeMap<String, Value> = [
            ("chatAddressId".to_string(), text(&address)),
            ("sendPosition".to_string(), Value::Bool(on)),
        ]
        .into();
        let out = moqui_core::service::call::sync(&format!("{CARE}.store#AddressPosition"), &parameters).unwrap();
        super::errors();
        (
            out_reason(&out),
            bed.field("moqui.chat.ChatAddress", "chatAddressId", &address, "sendPosition"),
        )
    };
    grant_to(&bed, "bob", "ChatBridgeAdmin");
    assert_eq!(store("bob", true).0, "notYours");
    assert_eq!(store("alice", true), (String::new(), "Y".to_string()));
    assert_eq!(store("bob", false), (String::new(), "N".to_string()));
}

#[test]
fn the_mesh_radios_layer_is_for_bridge_administrators_only() {
    let bed = bed();
    let _entered = bed.ctx.enter();
    bed.link();
    bed.grant("ChatBridgeAdmin");
    // a repeater the radio hears, with its position; Ann's radio is alice's address, with hers
    let mut repeater = Contact {
        key: PublicKey([7; 32]),
        kind: AdvertType::Repeater,
        flags: 0,
        out_path_len: 1,
        out_path: vec![7],
        name: "Ridge".to_string(),
        last_advert: 0,
        lat_e6: 46_100_000,
        lon_e6: -112_200_000,
        last_modified: 0,
    };
    repeater.last_advert = bed.hq.clock();
    bed.hq.add_contact(repeater);
    bed.ann.set_position(45.5, -111.25);
    bed.hq.add_contact(bed.ann.contact());
    // what the radio hears is read again at its next connect
    let connects = {
        let session = bed.session.borrow();
        session.as_ref().unwrap().radio.core.connection().status().connects
    };
    bed.hq.drop_client();
    let until = Instant::now() + WAIT;
    loop {
        let reconnected = {
            let session = bed.session.borrow();
            let status = session.as_ref().unwrap().radio.core.connection().status();
            status.connected && status.connects > connects
        };
        if reconnected && radio_field(&bed, "statusId") == "MrsConnected" {
            break;
        }
        assert!(Instant::now() < until, "the radio reconnected");
        bed.step();
    }
    bed.step();
    {
        let _authz = bed.ctx.disable_authz();
        bed.session.borrow_mut().as_mut().unwrap().refresh(&bed.facade);
    }
    assert!(
        radio_field(&bed, "heardJson").contains("\"lat\":46.1"),
        "{}",
        radio_field(&bed, "heardJson")
    );
    // the gauge's count of the radios heard in the last hour: the repeater's advert just now, and Ann's
    {
        let session = bed.session.borrow();
        let heard = crate::mesh::health::heard_now(&session.as_ref().unwrap().radio);
        assert!(heard >= 1, "the radios heard: {heard}");
    }
    // Ann's radio is alice's address: heard, but its position is not kept
    let heard: serde_json::Value = serde_json::from_str(&radio_field(&bed, "heardJson")).unwrap();
    let ann = key_of(&bed.ann).to_hex();
    let entry = heard["contacts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|contact| contact["key"] == serde_json::json!(ann))
        .cloned()
        .expect("Ann's radio is heard");
    assert!(entry["lat"].is_null() && entry["lon"].is_null(), "{entry}");
    login("alice");
    ok(
        &format!("{CARE}.set#RadioPosition"),
        &[
            ("meshRadioId", text(RADIO_ID)),
            ("latitude", text("45.9")),
            ("longitude", text("-111.9")),
        ],
    );
    let world = moqui_lib::json::from_json(&serde_json::json!({"west": -180, "south": -90, "east": 180, "north": 90}));
    let features = |user: &str| {
        login(user);
        let out = ok(
            &format!("{CARE}.find#RadioFeatures"),
            &[("extent", world.clone()), ("limit", Value::I64(50))],
        );
        let list = moqui_lib::json::to_json(out.get("features").unwrap_or(&Value::Null));
        list.as_array()
            .into_iter()
            .flatten()
            .map(|feature| feature["label"].as_str().unwrap_or_default().to_string())
            .collect::<Vec<_>>()
    };
    let shown = features("alice");
    assert!(
        shown.iter().any(|label| label.starts_with("Ridge (repeater")),
        "{shown:?}"
    );
    assert!(
        shown.iter().any(|label| label.contains("this server's radio")),
        "{shown:?}"
    );
    assert!(
        !shown.iter().any(|label| label.starts_with("Ann")),
        "a linked radio is its person's to share: {shown:?}"
    );
    assert!(features("bob").is_empty());
    // the server radio's own advert carries its setup's position, at the session's next refresh
    {
        let _authz = bed.ctx.disable_authz();
        bed.session.borrow_mut().as_mut().unwrap().refresh(&bed.facade);
    }
    let info = bed.session.borrow().as_ref().unwrap().radio.core.self_info().unwrap();
    assert_eq!((info.lat_e6, info.lon_e6), (45_900_000, -111_900_000));
}
