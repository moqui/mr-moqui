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

//! The frame of a parent level (`screen/frame.rs`): a user whose non-inheritable grants open an area below an app root,
//! and none the root, gets the root's level as the frame of a page they may open, and nothing more.

use moqui_lib::object::Value;

use super::{basic, request, World};
use crate::screen::serve_at;

const ROOT: &str = r#"<screen require-authentication="false"><subscreens default-item="App"/><widgets><subscreens-active/></widgets></screen>"#;

/// An app root with always-actions that fail when `frameProbe` is set, so a frame that ran them would fail, and a label
/// of its own; an area with its own leaf, and a screen the area's users may not open.
fn tree() -> (std::path::PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("moqui-frame-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App/Time")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen default-menu-title="App"><subscreens default-item="Home"/>
            <always-actions><if condition="frameProbe"><then><script>throw new Error('App actions ran')</script></then></if></always-actions>
            <widgets><label text="App menu of its own"/><subscreens-panel id="app-panel" type="popup"/></widgets></screen>"#,
    );
    write(
        "Root/App/Home.xml",
        r#"<screen default-menu-title="Home"><widgets><label text="App home"/></widgets></screen>"#,
    );
    write(
        "Root/App/Secret.xml",
        r#"<screen default-menu-title="Secret"><widgets><label text="Secret"/></widgets></screen>"#,
    );
    write(
        "Root/App/Time.xml",
        r#"<screen default-menu-title="Time"><subscreens default-item="Leave"/>
            <widgets><label text="Time frame"/><subscreens-panel id="time-panel"/></widgets></screen>"#,
    );
    write(
        "Root/App/Time/Leave.xml",
        r#"<screen default-menu-title="Leave"><widgets><label text="Leave requests"/></widgets></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    (dir, root)
}

/// A view grant of `group` on the screen at `location`, inheritable by the screens below it or not.
fn grant(world: &World, id: &str, group: &str, location: &str, inherit: bool) {
    grant_of(world, "AT_XML_SCREEN", id, group, location, inherit);
}

/// A view grant of `group` on the artifact of `artifact_type` named `name`.
fn grant_of(world: &World, artifact_type: &str, id: &str, group: &str, name: &str, inherit: bool) {
    let mut member = world.facade.make_value("moqui.security.ArtifactGroupMember").unwrap();
    member.set("artifactGroupId", Value::string(id));
    member.set("artifactName", Value::string(name));
    member.set("artifactTypeEnumId", Value::string(artifact_type));
    member.set("nameIsPattern", Value::string("N"));
    member.set("inheritAuthz", Value::string(if inherit { "Y" } else { "N" }));
    member.create(&world.facade).unwrap();
    let mut authz = world.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
    authz.set("artifactAuthzId", Value::string(id));
    authz.set("userGroupId", Value::string(group));
    authz.set("artifactGroupId", Value::string(id));
    authz.set("authzTypeEnumId", Value::string("AUTHZT_ALLOW"));
    authz.set("authzActionEnumId", Value::string("AUTHZA_VIEW"));
    authz.create(&world.facade).unwrap();
}

#[test]
fn a_parent_level_is_the_frame_of_a_page_below_it_the_user_may_open() {
    let (dir, root) = tree();
    let world = World::open_in_framework(
        "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
         </artifact-execution-facade></moqui-conf>",
    );
    world.user("self", Some("SELF"));
    world.user("staff", Some("STAFF"));
    let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
    grant(&world, "APP_STAFF", "STAFF", &at("Root/App.xml"), true);
    grant(&world, "TIME_SELF", "SELF", &at("Root/App/Time.xml"), false);
    grant(&world, "LEAVE_SELF", "SELF", &at("Root/App/Time/Leave.xml"), false);
    let get = |user: &str, path: &str, page: Option<&str>| {
        let mut get = request("GET", path);
        get.set_header("authorization", basic(user));
        if let Some(page) = page {
            get.set_header("X-Moqui-Page-Path", page);
        }
        serve_at(&world.factory, get, &root)
    };

    // the page itself: its parents are entered without their own check
    let leaf = get("self", "/App/Time/Leave.qvt", None);
    assert_eq!(leaf.status, 200, "{}", leaf.body_text());
    assert!(leaf.body_text().contains("Leave requests"), "{}", leaf.body_text());

    // the app root's level for that page: its placeholder alone, none of its actions run and nothing of its own written
    let frame = get("self", "/App.qvt?frameProbe=1", Some("/App/Time/Leave"));
    assert_eq!(frame.status, 200, "{}", frame.body_text());
    assert_eq!(
        frame.body_text(),
        r#"<div class="m-frame"><m-subscreens-active></m-subscreens-active></div>"#
    );
    assert_eq!(frame.header("X-Moqui-Qvt"), Some("merged-fragment"));
    assert_eq!(frame.header("Cache-Control"), Some("private, no-store"));
    // a level the user may open renders as itself, the header changing nothing
    let time = get("self", "/App/Time.qvt", Some("/App/Time/Leave"));
    assert_eq!(time.status, 200, "{}", time.body_text());
    assert!(
        time.body_text().contains("Time frame") && time.body_text().contains("<m-subscreens-tabs>"),
        "{}",
        time.body_text()
    );
    let staff = get("staff", "/App.qvt", Some("/App/Time/Leave"));
    assert_eq!(staff.status, 200, "{}", staff.body_text());
    assert!(
        staff.body_text().contains("App menu of its own"),
        "{}",
        staff.body_text()
    );

    // still refused: the root as a page of its own (no page, an html page, the root itself named), for a page the user
    // may not open, for a path that is not below it, and for one that does not resolve
    for (path, page) in [
        ("/App.qvt", None),
        ("/App", Some("/App/Time/Leave")),
        ("/App.qvt", Some("/App")),
        ("/App.qvt", Some("/App/Secret")),
        ("/App.qvt", Some("/App/Home")),
        ("/App/Secret.qvt", Some("/App/Time/Leave")),
        ("/App.qvt", Some("/App/Nowhere")),
        ("/App.qvt", Some("//Leave")),
    ] {
        let refused = get("self", path, page);
        assert_eq!(refused.status, 403, "{path} for {page:?}: {}", refused.body_text());
        assert!(!refused.body_text().contains("m-frame"), "{path} for {page:?}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_frame_keeps_the_tabs_of_a_tab_panel_and_never_the_steps_of_a_wizard() {
    let made = std::cell::Cell::new(0);
    let def = |widgets: &str| {
        made.set(made.get() + 1);
        let dir = std::env::temp_dir().join(format!("moqui-frame-text-{}-{}", std::process::id(), made.get()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("S.xml");
        std::fs::write(&file, format!("<screen><widgets>{widgets}</widgets></screen>")).unwrap();
        let context = crate::context::ExecutionContextFactory::test_context();
        let facade = crate::screen::ScreenFacade::of(context.factory());
        let def = facade.screen_def(context.factory(), &file.to_string_lossy()).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        crate::screen::frame::frame_text(&def)
    };
    assert_eq!(
        def(r#"<container><label text="x"/><subscreens-panel id="p"/></container>"#),
        r#"<div class="m-frame"><m-subscreens-tabs></m-subscreens-tabs><m-subscreens-active></m-subscreens-active></div>"#
    );
    assert_eq!(
        def(r#"<subscreens-menu/><form-single name="F"/><subscreens-active/>"#),
        r#"<div class="m-frame"><m-subscreens-tabs></m-subscreens-tabs><m-subscreens-active></m-subscreens-active></div>"#
    );
    assert_eq!(
        def(r#"<subscreens-panel id="w" type="wizard" finish-text="Done"/>"#),
        r#"<div class="m-frame"><m-subscreens-active></m-subscreens-active></div>"#
    );
    // only the first active level counts: a section's fail-widgets beside its widgets is not a second level
    assert_eq!(
        def(
            r#"<section name="S"><widgets><subscreens-menu/><subscreens-active/></widgets><fail-widgets><subscreens-panel id="f"/></fail-widgets></section>"#
        ),
        r#"<div class="m-frame"><m-subscreens-tabs></m-subscreens-tabs><m-subscreens-active></m-subscreens-active></div>"#
    );
    assert_eq!(
        def(r#"<label text="no placeholder"/>"#),
        r#"<div class="m-frame"><m-subscreens-active></m-subscreens-active></div>"#
    );
}

/// The terminal client's levels between the app root and the leaf (`.tui`): a self-service user refused an area between
/// the app and a page granted below it (People's Employees above Grievances) gets the area's level as the page's frame,
/// a tab bar of the subscreens they may open with the page's active, and nothing of the area's own.
#[test]
fn a_tui_parent_level_is_the_frame_of_a_page_below_it_with_the_tabs_the_user_may_open() {
    let dir = std::env::temp_dir().join(format!("moqui-frame-tui-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App/Area")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen default-menu-title="App"><subscreens default-item="Area"/><widgets><subscreens-panel id="app-panel"/></widgets></screen>"#,
    );
    write(
        "Root/App/Area.xml",
        r#"<screen default-menu-title="Area"><subscreens default-item="Other"/>
            <always-actions><if condition="frameProbe"><then><script>throw new Error('Area actions ran')</script></then></if></always-actions>
            <widgets><label text="Area header of its own"/><subscreens-panel id="area-panel"/></widgets></screen>"#,
    );
    write(
        "Root/App/Area/Cases.xml",
        r#"<screen default-menu-title="Cases" default-menu-index="1"><widgets><label text="My cases"/></widgets></screen>"#,
    );
    write(
        "Root/App/Area/Other.xml",
        r#"<screen default-menu-title="Other" default-menu-index="2"><widgets><label text="Other"/></widgets></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open_in_framework(
        "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
         </artifact-execution-facade></moqui-conf>",
    );
    world.user("self", Some("SELF"));
    world.user("staff", Some("STAFF"));
    let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
    grant(&world, "APP_STAFF", "STAFF", &at("Root/App.xml"), true);
    grant(&world, "CASES_SELF", "SELF", &at("Root/App/Area/Cases.xml"), true);
    let get = |user: &str, path: &str, page: Option<&str>| {
        let mut get = request("GET", path);
        get.set_header("authorization", basic(user));
        if let Some(page) = page {
            get.set_header("X-Moqui-Page-Path", page);
        }
        serve_at(&world.factory, get, &root)
    };

    // the page, as the client asks for the leaf
    let leaf = get("self", "/App/Area/Cases?renderMode=tui", None);
    assert_eq!(leaf.status, 200, "{}", leaf.body_text());
    assert!(leaf.body_text().contains("My cases"), "{}", leaf.body_text());

    // the area's level for it: the tabs the user may open (Cases, not Other), the page's active, and nothing else
    let frame = get("self", "/App/Area.tui?frameProbe=1", Some("/App/Area/Cases"));
    assert_eq!(frame.status, 200, "{}", frame.body_text());
    assert_eq!(frame.header("Cache-Control"), Some("private, no-store"));
    let body: serde_json::Value = serde_json::from_str(&frame.body_text()).unwrap();
    assert_eq!(body["screen"]["path"], "/App/Area", "{body}");
    assert_eq!(
        body["c"],
        serde_json::json!([{ "t": "subscreens", "id": "area-panel", "kind": "tab", "c": [], "items": [
            { "title": "Cases", "url": "/App/Area/Cases", "active": true, "disabled": false }
        ] }]),
        "{body}"
    );
    assert!(!frame.body_text().contains("Area header"), "{body}");
    assert!(body["parameters"].is_object() && body["messages"].is_object(), "{body}");

    // a level the user may open renders as itself; the area alone, or for a page the user may not open, is refused
    let staff = get("staff", "/App/Area.tui", Some("/App/Area/Cases"));
    assert_eq!(staff.status, 200, "{}", staff.body_text());
    assert!(
        staff.body_text().contains("Area header of its own"),
        "{}",
        staff.body_text()
    );
    // its menu items are on the page's path, which its own path stops above: the page's tab is the active one
    let body: serde_json::Value = serde_json::from_str(&staff.body_text()).unwrap();
    let tabs = body["c"]
        .as_array()
        .and_then(|nodes| nodes.iter().find(|node| node["t"] == "subscreens"))
        .map(|node| node["items"].clone());
    assert_eq!(
        tabs,
        Some(serde_json::json!([
            { "title": "Cases", "url": "/App/Area/Cases", "active": true, "disabled": false },
            { "title": "Other", "url": "/App/Area/Other", "active": false, "disabled": false }
        ])),
        "{body}"
    );
    for (path, page) in [
        ("/App/Area.tui", None),
        ("/App/Area.tui", Some("/App/Area/Other")),
        ("/App/Area.tui", Some("/App/Area")),
    ] {
        let refused = get("self", path, page);
        assert_eq!(refused.status, 403, "{path} for {page:?}: {}", refused.body_text());
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// BOSS ADM-UI-001: the implicit `actions` transition is the screen's to view, as its `.qvt` render is. An area granted
/// without inheritance and a page below it granted on its own: the Material shell's `GET <area>/actions` for the area's
/// server-static template answers the user who may view the area, with no grant of the transition itself, and is
/// refused to a user without the area's grant. A grant of the transition alone, without the screen, opens nothing; an
/// inheritable grant of the area opens the actions of the page below it.
#[test]
fn a_screens_actions_transition_answers_whoever_may_view_the_screen() {
    let dir = std::env::temp_dir().join(format!("moqui-frame-actions-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen default-menu-title="Area"><subscreens default-item="Leave"/>
            <actions client-context="areaNote"><set field="areaNote" value="from the area"/></actions>
            <widgets><subscreens-panel id="area-panel"/></widgets></screen>"#,
    );
    write(
        "Root/App/Leave.xml",
        r#"<screen default-menu-title="Leave" server-static="qvt">
            <actions client-context="leaveNote"><set field="leaveNote" value="from the page"/></actions>
            <widgets><label text="Leave requests"/></widgets></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open_in_framework(
        "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
         <artifact-execution type=\"AT_XML_SCREEN_TRANS\" authz-enabled=\"true\"/></artifact-execution-facade></moqui-conf>",
    );
    world.user("self", Some("SELF"));
    world.user("other", Some("OTHER"));
    world.user("trans", Some("TRANS"));
    world.user("staff", Some("STAFF"));
    let at = |name: &str| dir.join(name).to_string_lossy().into_owned();
    grant(&world, "AREA_SELF", "SELF", &at("Root/App.xml"), false);
    grant(&world, "LEAVE_SELF", "SELF", &at("Root/App/Leave.xml"), true);
    grant_of(
        &world,
        "AT_XML_SCREEN_TRANS",
        "AREA_ACTIONS_TRANS",
        "TRANS",
        &format!("{}/actions", at("Root/App.xml")),
        false,
    );
    grant(&world, "AREA_STAFF", "STAFF", &at("Root/App.xml"), true);
    let get = |user: &str, path: &str| {
        let mut get = request("GET", path);
        get.set_header("authorization", basic(user));
        serve_at(&world.factory, get, &root)
    };

    // the area and the page below it are the user's to view
    let area = get("self", "/App.qvt");
    assert_eq!(area.status, 200, "{}", area.body_text());
    let leaf = get("self", "/App/Leave.qvt");
    assert_eq!(leaf.status, 200, "{}", leaf.body_text());
    // and so the area's actions: its package, with what its actions put in the context for the client
    let actions = get("self", "/App/actions");
    assert_eq!(actions.status, 200, "{}", actions.body_text());
    assert!(actions.body_text().contains("from the area"), "{}", actions.body_text());

    // the same request by a user who may not view the area is refused for the permission
    let refused = get("other", "/App/actions");
    assert_eq!(refused.status, 403, "{}", refused.body_text());
    assert!(
        !refused.body_text().contains("from the area"),
        "{}",
        refused.body_text()
    );
    // a grant of `<area>/actions` alone, without the area: the screen is not the user's to view, so neither are its
    // actions (an AT_XML_SCREEN_TRANS record on the implicit transition decides nothing now)
    let transition_only = get("trans", "/App/actions");
    assert_eq!(transition_only.status, 403, "{}", transition_only.body_text());
    // an inheritable grant of the area reaches the page below it, its actions too
    let inherited = get("staff", "/App/Leave/actions");
    assert_eq!(inherited.status, 200, "{}", inherited.body_text());
    assert!(
        inherited.body_text().contains("from the page"),
        "{}",
        inherited.body_text()
    );
    let area_staff = get("staff", "/App/actions");
    assert_eq!(area_staff.status, 200, "{}", area_staff.body_text());
    let _ = std::fs::remove_dir_all(&dir);
}
