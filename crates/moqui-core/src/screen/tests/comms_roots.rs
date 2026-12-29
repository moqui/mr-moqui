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

//! The Comms apps of a server (`screen/comms_roots.rs`): the work suite's, which the setting names, the house suite's and one of no suite
//! that the launcher hides. Who opens which, by the page they are on and by the room a link is about.

use std::path::PathBuf;

use moqui_lib::object::Value;

use super::{basic, request, World};
use crate::screen::{comms_roots, serve_at, SUITE_HEADER};

const PAGE: &str = r#"<screen require-authentication="false">
    <transition name="root" read-only="true" begin-transaction="false"><actions><script><![CDATA[
        const out = ec.service.sync().name('org.moqui.ui.ShellServices.get#CommsRoot').disableAuthz().call()
        ec.web.sendJsonResponse([out.appRoot].concat(Array.from(out.appRootList, (root) => `${root.path} ${root.suite}`)))
    ]]></script></actions><default-response type="none"/></transition>
    <subscreens default-item="apps"/><widgets><subscreens-active/></widgets></screen>"#;

/// A room of the house is the one named HOUSE, and its page is one of the house H&1; the service has no answer for BROKEN.
const SERVICES: &str = r#"<services><service verb="get" noun="RoomSuite" authenticate="false">
    <in-parameters><parameter name="chatRoomId"/></in-parameters><out-parameters><parameter name="suite"/><parameter name="pageParameters" type="Map"/></out-parameters>
    <actions><script><![CDATA[
        if (chatRoomId === 'BROKEN') throw new Error('no answer')
        suite = chatRoomId === 'HOUSE' ? 'house' : null
        pageParameters = suite ? {houseId: 'H&1', floor: null} : null
    ]]></script></actions></service></services>"#;

struct Comms {
    dir: PathBuf,
    world: World,
}

impl Drop for Comms {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// `WorkComms` for the group WORK, `HouseComms` for HOUSE, `PlainComms` for PLAIN: carol is in HOUSE, dan in WORK, eve in PLAIN, bob in all
/// three and fay in none.
fn comms(name: &str) -> Comms {
    let dir = std::env::temp_dir().join(format!("moqui-comms-roots-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Apps")).unwrap();
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    std::fs::create_dir_all(dir.join("service/test")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", PAGE);
    write("service/test/Rooms.xml", SERVICES);
    write(
        "Root/apps.xml",
        r#"<screen require-authentication="false"><subscreens>
            <subscreens-item name="PlainComms" menu-include="false" location="{dir}/Apps/PlainComms.xml"/>
            <subscreens-item name="HouseComms" menu-title="Comms" menu-index="1" location="{dir}/Apps/HouseComms.xml"/>
            <subscreens-item name="WorkComms" menu-title="Comms" menu-index="2" location="{dir}/Apps/WorkComms.xml"/>
            <subscreens-item name="Other" menu-title="Other" menu-index="3" location="{dir}/Apps/Other.xml"/>
        </subscreens><widgets><subscreens-active/></widgets></screen>"#,
    );
    for (app, says) in [
        ("PlainComms", r#"comms="true""#),
        ("HouseComms", r#"suite="house" comms="true""#),
        ("WorkComms", r#"suite="work" comms="true""#),
        ("Other", r#"suite="house""#),
    ] {
        write(
            &format!("Apps/{app}.xml"),
            &format!(
                r#"<screen require-authentication="true"><shell-providers {says}/><widgets><label text="page"/></widgets></screen>"#
            ),
        );
    }
    let world = World::open(&format!(
        r#"<moqui-conf><webapp-list><webapp name="webroot"><root-screen host=".*" location="{base}/Root.xml"/></webapp></webapp-list>
            <artifact-execution-facade><artifact-execution type="AT_XML_SCREEN" authz-enabled="true"/></artifact-execution-facade>
            <comms app-root="/apps/WorkComms/" room-suite-service="test.Rooms.get#RoomSuite"/></moqui-conf>"#
    ));
    for (user, group) in [
        ("bob", Some("ALL_THREE")),
        ("carol", Some("HOUSE")),
        ("dan", Some("WORK")),
        ("eve", Some("PLAIN")),
        ("fay", None),
    ] {
        world.user(user, group);
    }
    for (app, group) in [("PlainComms", "PLAIN"), ("HouseComms", "HOUSE"), ("WorkComms", "WORK")] {
        for group in [group, "ALL_THREE"] {
            world.grant_screen(
                &format!("{app}_{group}"),
                group,
                &format!("{base}/Apps/{app}.xml"),
                "AUTHZT_ALWAYS",
            );
        }
    }
    {
        let ctx = world.factory.new_context();
        let _entered = ctx.enter();
        let shell = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/components/base/framework/service/org/moqui/ui/ShellServices.xml");
        let failures = crate::service::lint(&[dir.join("service/test/Rooms.xml"), shell]).unwrap();
        assert!(failures.is_empty(), "{failures:?}");
    }
    Comms { dir, world }
}

impl Comms {
    /// The root for links of `user` on a page of `suite`, and after it each they may open with its suite.
    fn own(&self, user: &str, suite: &str) -> Vec<String> {
        let mut get = request("GET", "/root");
        get.set_header("authorization", basic(user));
        get.set_header(SUITE_HEADER, suite);
        let root = self.dir.join("Root.xml").to_string_lossy().into_owned();
        let response = serve_at(&self.world.factory, get, &root);
        assert_eq!(response.status, 200, "{}", response.body_text());
        serde_json::from_str(&response.body_text()).unwrap()
    }
}

/// The page's suite decides for who may open several; who may open one gets it on every page; who may open none the setting's.
#[test]
fn a_person_gets_the_comms_app_of_the_page_else_one_they_may_open() {
    let comms = comms("own");
    let on = |user: &str, suite: &str| comms.own(user, suite);
    let (work, house, plain) = ("/qapps/WorkComms", "/qapps/HouseComms", "/qapps/PlainComms");
    let listed = [
        "/qapps/HouseComms house".to_string(),
        "/qapps/PlainComms ".to_string(),
        "/qapps/WorkComms work".to_string(),
    ];
    assert_eq!(on("bob", "house")[0], house);
    assert_eq!(on("bob", "house")[1..], listed, "of the suite, of none, of another");
    assert_eq!(on("bob", "work")[0], work);
    for suite in ["house", "work"] {
        assert_eq!(on("carol", suite), [house, &listed[0]], "{suite}");
        assert_eq!(on("dan", suite), [work, &listed[2]], "{suite}");
        assert_eq!(on("eve", suite), [plain, &listed[1]], "{suite}");
        assert_eq!(on("fay", suite), [work], "the setting's, and none to open");
    }
}

/// The links for others: the room's suite first where it is known, else the setting's; the ones the launcher hides last.
#[test]
fn the_links_for_others_prefer_the_suite_of_the_room() {
    let comms = comms("others");
    let context = comms.world.factory.new_context();
    let _entered = context.enter();
    let factory = &comms.world.factory;
    let links = |room: &str| comms_roots::room_links(factory, "?chatRoomId=R1", room);
    let (work, house, plain) = (
        "/qapps/WorkComms?chatRoomId=R1",
        "/qapps/HouseComms?chatRoomId=R1",
        "/qapps/PlainComms?chatRoomId=R1",
    );
    assert_eq!(links("ANY"), [work, house, plain]);
    // in the apps of its suite the page is the room's
    let in_house = "/qapps/HouseComms?chatRoomId=R1&houseId=H%261";
    assert_eq!(links("HOUSE"), [in_house, plain, work]);
    assert_eq!(
        comms_roots::room_links(factory, "/Chat", "HOUSE")[0],
        "/qapps/HouseComms/Chat?houseId=H%261"
    );
    // a service that fails says nothing of the room
    assert_eq!(links("BROKEN"), [work, house, plain]);

    let users = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    let addressed = crate::notify::for_recipients(
        &comms.world.facade,
        links("HOUSE"),
        &users(&["bob", "carol", "dan", "eve", "fay"]),
    );
    let addressed: Vec<(String, Vec<String>)> = addressed.into_iter().map(|group| (group.link, group.users)).collect();
    assert_eq!(
        addressed,
        [
            (in_house.to_string(), users(&["bob", "carol", "fay"])),
            (plain.to_string(), users(&["eve"])),
            (work.to_string(), users(&["dan"])),
        ]
    );
    // one text for them all: a link that each may open, else none
    let for_all = |names: &[&str]| comms_roots::for_all(factory, links("ANY"), &users(names));
    assert_eq!(for_all(&["bob", "carol"]), [house]);
    assert_eq!(
        for_all(&["carol", "no account"]),
        [house],
        "who has no open account reads nothing"
    );
    assert!(for_all(&["bob", "carol", "dan"]).is_empty());

    // the caller's own rights are no part of what another opens
    assert_eq!(comms_roots::root_of(factory, "carol"), "/qapps/HouseComms");
    assert_eq!(comms_roots::root_of(factory, "bob"), "/qapps/WorkComms");
    assert_eq!(comms_roots::root_of(factory, "fay"), "/qapps/WorkComms");
}

/// Another's app is answered to code of the server, not to a caller that authorization holds.
#[test]
fn the_app_of_another_user_is_the_servers_to_ask() {
    let comms = comms("another");
    let context = comms.world.factory.new_context();
    let _entered = context.enter();
    crate::user::session::set_user("bob", "bob");
    let service = "org.moqui.ui.ShellServices.get#CommsRoot";
    let ask = |disable_authz: bool| {
        let options = crate::service::call::CallOptions {
            disable_authz,
            ..Default::default()
        };
        let asked = std::collections::BTreeMap::from([("userId".to_string(), Value::string("carol"))]);
        crate::service::call::sync_checked(service, &asked, &options)
    };
    assert!(ask(false).is_err());
    context.message().clear_errors();
    assert_eq!(ask(true).unwrap()["appRoot"], Value::string("/qapps/HouseComms"));
}
