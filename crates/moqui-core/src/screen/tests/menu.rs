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

//! The menu data of the `menuData` transition (`sri.getMenuData`): the user-specific menu as JSON, with the
//! pre-actions of the screens on the path run for their titles, the subscreens the user may not view dropped, and a
//! subscreen that does not load logged and left out. And the menu images of the app list.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::{basic, request, World};
use crate::screen::serve_at;

fn screen_authz_conf() -> &'static str {
    "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/></artifact-execution-facade></moqui-conf>"
}

/// A root screen with the `menuData` transition of webroot.xml.
const ROOT: &str = r#"<screen require-authentication="false">
    <transition name="menuData" read-only="true" allow-extra-path="true"><actions><script><![CDATA[
        const menuDataList = sri.getMenuData(sri.getScreenUrlInfo().extraPathNameList)
        if (menuDataList != null) ec.web.sendJsonResponse(menuDataList)
    ]]></script></actions><default-response type="none"/></transition>
    <subscreens default-item="App"/>
    <widgets><subscreens-active/></widgets>
</screen>"#;

/// [`ROOT`], an app with an open screen, a screen only the admin group may
/// view, and a screen that takes a required parameter. The open screen's pre-actions set the title its menu item shows.
fn tree(name: &str) -> (PathBuf, String) {
    let dir = std::env::temp_dir().join(format!("moqui-menu-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen require-authentication="true" default-menu-title="The App">
            <subscreens default-item="Open">
                <subscreens-item name="Open" menu-title="${openTitle}" location="{dir}/Root/App/Open.xml"/>
                <subscreens-item name="Secret" menu-title="Secret" location="{dir}/Root/App/Secret.xml"/>
                <subscreens-item name="Needs" menu-title="Needs" location="{dir}/Root/App/Needs.xml"/>
            </subscreens>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Root/App/Open.xml",
        r#"<screen require-authentication="true" default-menu-title="Open">
            <pre-actions><set field="openTitle" value="Open Sesame"/></pre-actions>
            <widgets><label text="open"/></widgets></screen>"#,
    );
    write(
        "Root/App/Secret.xml",
        r#"<screen require-authentication="true" default-menu-title="Secret"><widgets><label text="secret"/></widgets></screen>"#,
    );
    write(
        "Root/App/Needs.xml",
        r#"<screen require-authentication="true" default-menu-title="Needs"><parameter name="needId" required="true"/><widgets/></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    (dir, root)
}

/// Allow `group` to view the screen at `location`, in an artifact group of its own.
fn allow(world: &World, id: &str, group: &str, location: &str) {
    world.grant_screen(id, group, location, "AUTHZT_ALWAYS");
}

fn get_menu(world: &World, root: &str, user: Option<&str>, path: &str) -> (u16, serde_json::Value) {
    let mut get = request("GET", path);
    if let Some(user) = user {
        get.set_header("authorization", basic(user));
    }
    let response = serve_at(&world.factory, get, root);
    let json = serde_json::from_str(&response.body_text()).unwrap_or(serde_json::Value::Null);
    (response.status, json)
}

#[test]
fn menu_data_lists_what_the_user_may_view_and_runs_the_pre_actions_for_titles() {
    let (dir, root) = tree("view");
    let world = World::open(screen_authz_conf());
    world.user("admin", Some("ADMIN"));
    world.user("plain", None);
    // a grant on a screen reaches the screens below it, so the app itself has none
    allow(
        &world,
        "OPEN_VIEW",
        "ALL_USERS",
        &dir.join("Root/App/Open.xml").to_string_lossy(),
    );
    allow(
        &world,
        "SECRET_VIEW",
        "ADMIN",
        &dir.join("Root/App/Secret.xml").to_string_lossy(),
    );
    // the app's subscreens, with the ones the files add
    let names = |menu: &serde_json::Value| -> Vec<String> {
        menu[0]["subscreens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap().to_string())
            .collect()
    };

    let (status, menu) = get_menu(&world, &root, Some("plain"), "/menuData/App/Open");
    assert_eq!(status, 200, "{menu}");
    let items = names(&menu);
    assert!(items.contains(&"Open".to_string()), "{items:?}");
    assert!(!items.contains(&"Secret".to_string()), "{items:?}");
    assert!(
        !items.contains(&"Needs".to_string()),
        "a missing required parameter drops the item: {items:?}"
    );
    // the title was set by the pre-actions of the screens on the path (the first two, the root and the app, are skipped), and the last item is the target
    let open = menu[0]["subscreens"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["name"] == "Open")
        .unwrap();
    assert_eq!(open["title"], "Open Sesame", "{menu}");
    assert_eq!(open["active"], true);
    assert_eq!(menu[0]["name"], "App");
    assert_eq!(menu[0]["title"], "The App");
    assert_eq!(menu[1]["name"], "Open");
    assert_eq!(menu[1]["path"], "/App/Open");

    let (_, admin) = get_menu(&world, &root, Some("admin"), "/menuData/App/Open");
    assert!(names(&admin).contains(&"Secret".to_string()), "{admin}");

    // a screen the user may not view is 403, nobody is 401, and no such screen is 404
    let (status, _) = get_menu(&world, &root, Some("plain"), "/menuData/App/Secret");
    assert_eq!(status, 403);
    let (status, _) = get_menu(&world, &root, None, "/menuData/App/Open");
    assert_eq!(status, 401);
    let (status, _) = get_menu(&world, &root, Some("admin"), "/menuData/App/Nothing");
    assert_eq!(status, 404);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `path_decision` names the first frame that refuses a path, which `granting_groups` turns into what would grant it,
/// and an artifact group the user turned off for agents refuses the screen it grants (user/withhold.rs).
#[test]
fn a_path_decision_names_the_frame_that_refuses() {
    use crate::screen::{path_decision, PathDecision, PathRefusal};
    let (dir, root) = tree("decision");
    let world = World::open(screen_authz_conf());
    world.user("plain", None);
    let location = |name: &str| dir.join(format!("Root/App/{name}.xml")).to_string_lossy().into_owned();
    allow(&world, "OPEN_VIEW", "ALL_USERS", &location("Open"));
    allow(&world, "SECRET_VIEW", "ADMIN", &location("Secret"));
    world.grant_screen("NEEDS_DENY", "ALL_USERS", &location("Needs"), "AUTHZT_DENY");
    let context = world.factory.new_context();
    let _entered = context.enter();
    crate::user::session::set_user("plain", "plain");
    // a deny record that matched the refusing frame says so; no record allowing it does not
    assert_eq!(
        path_decision(&world.factory, &root, "/App/Needs").unwrap(),
        PathDecision::Refused(PathRefusal {
            artifact_type: "AT_XML_SCREEN".to_string(),
            name: location("Needs"),
            action: "view".to_string(),
            denied_by_record: true,
        })
    );

    assert_eq!(
        path_decision(&world.factory, &root, "/App/Open").unwrap(),
        PathDecision::Permitted
    );
    let refused = PathDecision::Refused(PathRefusal {
        artifact_type: "AT_XML_SCREEN".to_string(),
        name: location("Secret"),
        action: "view".to_string(),
        denied_by_record: false,
    });
    assert_eq!(path_decision(&world.factory, &root, "/App/Secret").unwrap(), refused);
    assert!(!crate::screen::path_permitted(&world.factory, &root, "/App/Secret").unwrap());
    let granting = crate::user::withhold::granting_groups("AT_XML_SCREEN", &location("Secret"), "view").unwrap();
    assert_eq!(granting.len(), 1, "{granting:?}");
    assert_eq!(granting[0].artifact_group_id, "SECRET_VIEW");
    assert_eq!(granting[0].user_groups, ["ADMIN"]);

    crate::user::withhold::set_withheld(Some(Arc::new(crate::user::withhold::Withheld {
        artifact_groups: ["OPEN_VIEW".to_string()].into(),
        ..Default::default()
    })));
    assert_eq!(
        path_decision(&world.factory, &root, "/App/Open").unwrap(),
        PathDecision::Refused(PathRefusal {
            artifact_type: "AT_XML_SCREEN".to_string(),
            name: location("Open"),
            action: "view".to_string(),
            denied_by_record: false,
        })
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// `path_decision` of a transition: the transition's single service refuses on its own frame, and once the service is
/// granted, the transition refuses on the transition frame, the screen's view grant not covering its action.
#[test]
fn a_path_decision_names_a_refusing_transition_or_single_service() {
    use crate::screen::{path_decision, PathDecision, PathRefusal};
    let dir = std::env::temp_dir().join(format!("moqui-menu-decision-acts-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    std::fs::write(
        dir.join("Root.xml"),
        format!(
            r#"<screen require-authentication="false"><subscreens default-item="Acts">
                <subscreens-item name="Acts" location="{base}/Root/Acts.xml"/></subscreens>
                <widgets><subscreens-active/></widgets></screen>"#
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Acts.xml"),
        r#"<screen require-authentication="true">
            <transition name="save"><service-call name="update#test.Acts"/><default-response url="."/></transition>
            <transition name="go" authz-action="update"><default-response url="."/></transition>
            <widgets><label text="acts"/></widgets></screen>"#,
    )
    .unwrap();
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let acts = dir.join("Root/Acts.xml").to_string_lossy().into_owned();
    let world = World::open(
        "<moqui-conf><artifact-execution-facade>\
            <artifact-execution type=\"AT_XML_SCREEN\" authz-enabled=\"true\"/>\
            <artifact-execution type=\"AT_XML_SCREEN_TRANS\" authz-enabled=\"true\"/>\
            <artifact-execution type=\"AT_SERVICE\" authz-enabled=\"true\"/>\
        </artifact-execution-facade></moqui-conf>",
    );
    world.user("plain", None);
    allow(&world, "ACTS_VIEW", "ALL_USERS", &acts);
    let context = world.factory.new_context();
    let _entered = context.enter();
    crate::user::session::set_user("plain", "plain");
    let refused = |artifact_type: &str, name: &str, action: &str| {
        PathDecision::Refused(PathRefusal {
            artifact_type: artifact_type.to_string(),
            name: name.to_string(),
            action: action.to_string(),
            denied_by_record: false,
        })
    };

    assert_eq!(
        path_decision(&world.factory, &root, "/Acts").unwrap(),
        PathDecision::Permitted
    );
    assert_eq!(
        path_decision(&world.factory, &root, "/Acts/save").unwrap(),
        refused("AT_SERVICE", "update#test.Acts", "update")
    );
    assert_eq!(
        path_decision(&world.factory, &root, "/Acts/go").unwrap(),
        refused("AT_XML_SCREEN_TRANS", &format!("{acts}/go"), "update")
    );
    {
        let _authz = context.disable_authz();
        let mut member = world.facade.make_value("moqui.security.ArtifactGroupMember").unwrap();
        member.set("artifactGroupId", moqui_lib::object::Value::string("ACTS_SAVE"));
        member.set("artifactName", moqui_lib::object::Value::string("update#test.Acts"));
        member.set("artifactTypeEnumId", moqui_lib::object::Value::string("AT_SERVICE"));
        member.create(&world.facade).unwrap();
        let mut authz = world.facade.make_value("moqui.security.ArtifactAuthz").unwrap();
        authz.set("artifactAuthzId", moqui_lib::object::Value::string("ACTS_SAVE"));
        authz.set("userGroupId", moqui_lib::object::Value::string("ALL_USERS"));
        authz.set("artifactGroupId", moqui_lib::object::Value::string("ACTS_SAVE"));
        authz.set("authzTypeEnumId", moqui_lib::object::Value::string("AUTHZT_ALLOW"));
        authz.set("authzActionEnumId", moqui_lib::object::Value::string("AUTHZA_ALL"));
        authz.create(&world.facade).unwrap();
    }
    crate::user::session::set_user("other", "other");
    crate::user::session::set_user("plain", "plain");
    assert_eq!(
        path_decision(&world.factory, &root, "/Acts/save").unwrap(),
        refused("AT_XML_SCREEN_TRANS", &format!("{acts}/save"), "update")
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The titles of the subscreens (the qapps tabs and drawer) are in the user's locale, as those of the screens on the path.
#[test]
fn menu_data_titles_are_in_the_users_locale() {
    let (dir, root) = tree("l10n");
    let world = World::open(screen_authz_conf());
    world.user("admin", Some("ADMIN"));
    for (id, file) in [
        ("OPEN_VIEW", "Root/App/Open.xml"),
        ("SECRET_VIEW", "Root/App/Secret.xml"),
    ] {
        allow(&world, id, "ADMIN", &dir.join(file).to_string_lossy());
    }
    let mut account = world
        .facade
        .find("moqui.security.UserAccount")
        .unwrap()
        .eq("userId", moqui_lib::object::Value::string("admin"))
        .one()
        .unwrap()
        .unwrap();
    account.set("locale", moqui_lib::object::Value::string("es_MX"));
    account.update(&world.facade).unwrap();
    for (original, localized) in [("Secret", "Secreto"), ("The App", "La Aplicación")] {
        let mut row = world.facade.make_value("moqui.basic.LocalizedMessage").unwrap();
        row.set("original", moqui_lib::object::Value::string(original));
        row.set("locale", moqui_lib::object::Value::string("es"));
        row.set("localized", moqui_lib::object::Value::string(localized));
        row.create(&world.facade).unwrap();
    }
    let (status, menu) = get_menu(&world, &root, Some("admin"), "/menuData/App/Open");
    assert_eq!(status, 200, "{menu}");
    let title = |name: &str| {
        menu[0]["subscreens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name)
            .map(|item| item["title"].clone())
    };
    assert_eq!(title("Secret").unwrap(), "Secreto", "{menu}");
    assert_eq!(
        title("Open").unwrap(),
        "Open Sesame",
        "expanded after the lookup: {menu}"
    );
    assert_eq!(menu[0]["title"], "La Aplicación");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A subscreen that does not parse, and one whose actions are not JavaScript, are logged by location and left out of the
/// menu data and of the html menu, and their siblings and the parent still render (AGENTS.md failure tolerance).
#[test]
fn a_subscreen_that_does_not_load_is_logged_and_left_out_of_the_menu() {
    let dir = std::env::temp_dir().join(format!("moqui-menu-broken-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen require-authentication="false" default-menu-title="The App">
            <subscreens default-item="Open">
                <subscreens-item name="Open" menu-title="Open" location="{dir}/Root/App/Open.xml"/>
                <subscreens-item name="Broken" menu-title="Broken" location="{dir}/Root/App/Broken.xml"/>
                <subscreens-item name="Script" menu-title="Script" location="{dir}/Root/App/Script.xml"/>
                <subscreens-item name="Other" menu-title="Other" location="{dir}/Root/App/Other.xml"/>
            </subscreens>
            <widgets><subscreens-menu/><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Root/App/Open.xml",
        r#"<screen require-authentication="false"><widgets><label text="open"/></widgets></screen>"#,
    );
    write(
        "Root/App/Broken.xml",
        r#"<screen require-authentication="false"><widgets><label text="broken"></widgets></screen>"#,
    );
    write(
        "Root/App/Script.xml",
        r#"<screen require-authentication="false"><actions><script>const x = ;</script></actions><widgets/></screen>"#,
    );
    write(
        "Root/App/Other.xml",
        r#"<screen require-authentication="false"><widgets><label text="other"/></widgets></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    world.user("plain", None);

    let lines = Arc::new(Mutex::new(Vec::new()));
    let (menu, page) = tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
        let menu = get_menu(&world, &root, Some("plain"), "/menuData/App/Open");
        let mut get = request("GET", "/App/Open");
        get.set_header("authorization", basic("plain"));
        (menu, serve_at(&world.factory, get, &root))
    });
    let (status, menu) = menu;
    assert_eq!(status, 200, "{menu}");
    let names: Vec<&str> = menu[0]["subscreens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["Open", "Other"], "{menu}");
    assert_eq!(menu[1]["name"], "Open");
    // the html menu leaves them out the same way, and the page renders
    assert_eq!(page.status, 200, "{}", page.body_text());
    let body = page.body_text();
    assert!(body.contains("open") && body.contains("/App/Other"), "{body}");
    assert!(!body.contains("/App/Broken"), "{body}");
    let logged = lines.lock().unwrap().join("\n");
    for name in ["Broken", "Script"] {
        let location = dir.join(format!("Root/App/{name}.xml")).to_string_lossy().into_owned();
        assert!(
            logged.contains(&format!("Leaving subscreen {name} [{location}]")),
            "{name} in {logged}"
        );
    }
    assert!(logged.contains("does not match"), "{logged}");
    assert!(logged.contains("not JavaScript"), "{logged}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app list (`apps/AppList.xml`) draws an app's icon menu image as a Quasar icon (`q-icon`) in qvt and in the Material
/// Symbols font in html, and keeps an `fa fa-*` image as the classes of an `i` element. With no suite the apps are one
/// untitled group.
#[test]
fn the_app_list_draws_a_quasar_icon_name_and_keeps_fa_classes() {
    let app_list = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/webroot/screen/webroot/apps/AppList.xml")
        .to_string_lossy()
        .into_owned();
    let dir = std::env::temp_dir().join(format!("moqui-menu-app-list-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/apps")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| {
        std::fs::write(
            dir.join(path),
            text.replace("{dir}", &base).replace("{appList}", &app_list),
        )
        .unwrap()
    };
    write(
        "Root.xml",
        r#"<screen require-authentication="false"><subscreens default-item="apps">
            <subscreens-item name="apps" location="{dir}/Root/apps.xml"/></subscreens><widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Root/apps.xml",
        r#"<screen require-authentication="false"><subscreens default-item="AppList">
            <subscreens-item name="AppList" location="{appList}" menu-include="false"/>
            <subscreens-item name="Hub" menu-title="Hub" location="{dir}/Root/apps/Hub.xml"/>
            <subscreens-item name="Fa" menu-title="Fa" location="{dir}/Root/apps/Fa.xml"/>
        </subscreens><widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Root/apps/Hub.xml",
        r#"<screen require-authentication="false" menu-image="sym_o_hub" menu-image-type="icon"><widgets/></screen>"#,
    );
    write(
        "Root/apps/Fa.xml",
        r#"<screen require-authentication="false" menu-image="fa fa-home" menu-image-type="icon"><widgets/></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    world.user("plain", None);
    let body = |path: &str| {
        let mut get = request("GET", path);
        get.set_header("authorization", basic("plain"));
        let response = serve_at(&world.factory, get, &root);
        assert_eq!(response.status, 200, "{path}: {}", response.body_text());
        response.body_text()
    };
    let qvt = body("/apps/AppList.qvt");
    assert!(
        qvt.contains(r#"<q-icon name="sym_o_hub"></q-icon><div class="m-app-tile-label">Hub</div>"#),
        "{qvt}"
    );
    assert!(
        qvt.contains(r#"<i class="fa fa-home m-app-tile-icon"></i><div class="m-app-tile-label">Fa</div>"#),
        "{qvt}"
    );
    super::qvt::assert_compiles(&["AppList".to_string()], std::slice::from_ref(&qvt));
    let html = body("/apps/AppList");
    assert!(
        html.contains(r#"<span class="material-symbols-outlined">hub</span><span>Hub</span>"#),
        "{html}"
    );
    assert!(html.contains(r#"<i class="fa fa-home"></i><span>Fa</span>"#), "{html}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The app list (`apps/AppList.xml`) lists only the apps the user may view, and a link drawn in a screen is disabled
/// when the user may not open its target. The webroot's seed data grants AppList to all users with an inheritable
/// record; a check made while it renders is decided on a fresh stack, as Java's `ScreenUrlInfo.isPermitted`, so that
/// grant does not reach the sibling apps: `Open` has a grant of its own and shows, `Secret` has none and stays out.
#[test]
fn a_menu_or_link_check_does_not_inherit_from_the_screen_rendering_it() {
    let app_list = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/webroot/screen/webroot/apps/AppList.xml")
        .to_string_lossy()
        .into_owned();
    let dir = std::env::temp_dir().join(format!("moqui-menu-app-view-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/apps")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| {
        std::fs::write(
            dir.join(path),
            text.replace("{dir}", &base).replace("{appList}", &app_list),
        )
        .unwrap()
    };
    write(
        "Root.xml",
        r#"<screen require-authentication="false"><subscreens default-item="apps">
            <subscreens-item name="apps" location="{dir}/Root/apps.xml"/></subscreens><widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Root/apps.xml",
        r#"<screen require-authentication="false"><subscreens default-item="AppList">
            <subscreens-item name="AppList" location="{appList}" menu-include="false"/>
            <subscreens-item name="Links" location="{dir}/Root/apps/Links.xml" menu-include="false"/>
            <subscreens-item name="Open" menu-title="Open" location="{dir}/Root/apps/Open.xml"/>
            <subscreens-item name="Secret" menu-title="Secret" location="{dir}/Root/apps/Secret.xml"/>
        </subscreens><widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Root/apps/Links.xml",
        r#"<screen require-authentication="true"><widgets><render-mode><text type="html"><![CDATA[
            open=${sri.buildUrl("/apps/Open").getDisableLink()} secret=${sri.buildUrl("/apps/Secret").getDisableLink()}
        ]]></text></render-mode></widgets></screen>"#,
    );
    for name in ["Open", "Secret"] {
        write(
            &format!("Root/apps/{name}.xml"),
            r#"<screen require-authentication="true"><widgets><label text="app"/></widgets></screen>"#,
        );
    }
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open(screen_authz_conf());
    world.user("plain", Some("VIEWERS"));
    // AppList and Links as the seed data grants AppList; the Open app as an app grants itself; nothing for Secret.
    world.grant_screen("APPLIST_VIEW", "VIEWERS", &app_list, "AUTHZT_ALLOW");
    let location = |name: &str| dir.join(format!("Root/apps/{name}.xml")).to_string_lossy().into_owned();
    world.grant_screen("LINKS_VIEW", "VIEWERS", &location("Links"), "AUTHZT_ALLOW");
    world.grant_screen("OPEN_VIEW", "VIEWERS", &location("Open"), "AUTHZT_ALWAYS");
    let body = |path: &str| {
        let mut get = request("GET", path);
        get.set_header("authorization", basic("plain"));
        let response = serve_at(&world.factory, get, &root);
        assert_eq!(response.status, 200, "{path}: {}", response.body_text());
        response.body_text()
    };
    let list = body("/apps/AppList");
    assert!(
        list.contains("/apps/Open") && list.contains("<span>Open</span></a>"),
        "{list}"
    );
    assert!(!list.contains("Secret"), "{list}");
    let links = body("/apps/Links");
    assert!(links.contains("open=false secret=true"), "{links}");
    // A check is not a use, Java's isAccess: only opening the Secret app records a failure.
    let failures = || {
        world
            .facade
            .find("moqui.security.ArtifactAuthzFailure")
            .unwrap()
            .list()
            .unwrap()
            .len()
    };
    assert_eq!(failures(), 0);
    let mut get = request("GET", "/apps/Secret");
    get.set_header("authorization", basic("plain"));
    assert_eq!(serve_at(&world.factory, get, &root).status, 403);
    assert_eq!(failures(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A component adds a suite to the app list (`apps/AppList.xml`) with a `screen-extend` of it. The suite's template for the
/// render mode lays out the apps of its component, which do not show again among the other applications; a mode with no
/// template shows the suite as a titled group; a suite the user may open no app of is left out.
#[test]
fn a_suite_from_a_screen_extend_lays_out_the_apps_of_its_component() {
    let app_list = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/webroot/screen/webroot/apps/AppList.xml")
        .to_string_lossy()
        .into_owned();
    let dir = std::env::temp_dir().join(format!("moqui-menu-app-suite-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| {
        let path = dir.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text.replace("{dir}", &base).replace("{appList}", &app_list)).unwrap()
    };
    write(
        "Root.xml",
        r#"<screen require-authentication="false"><subscreens default-item="apps">
            <subscreens-item name="apps" location="{dir}/Root/apps.xml"/></subscreens><widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Root/apps.xml",
        r#"<screen require-authentication="false"><subscreens default-item="AppList">
            <subscreens-item name="AppList" location="{appList}" menu-include="false"/>
            <subscreens-item name="Alpha" menu-title="Alpha" menu-index="1" location="component://suitetest/screen/Alpha.xml"/>
            <subscreens-item name="Beta" menu-title="Beta" menu-index="2" location="component://suitetest/screen/Beta.xml"/>
            <subscreens-item name="Plain" menu-title="Plain" menu-index="3" location="{dir}/Root/apps/Plain.xml"/>
        </subscreens><widgets><subscreens-active/></widgets></screen>"#,
    );
    for path in [
        "suitetest/screen/Alpha.xml",
        "suitetest/screen/Beta.xml",
        "Root/apps/Plain.xml",
    ] {
        write(
            path,
            r#"<screen require-authentication="false" menu-image="sym_o_hub" menu-image-type="icon"><widgets/></screen>"#,
        );
    }
    // The AppList here is a file, so its screen-extend is found by the path after /screen/.
    write(
        "suitetest/screen-extend/webroot/apps/AppList.xml",
        r#"<screen-extend><actions-extend when="append"><script><![CDATA[
            appSuites.push({name: 'Suite', title: 'Test Suite', component: 'suitetest', order: 10,
                templates: {html: 'component://suitetest/template/AppList.html.fancy', qvt: 'component://suitetest/template/AppList.qvt.fancy'}})
            appSuites.push({name: 'Empty', title: 'Empty Suite', component: 'nothing', order: 5})
        ]]></script></actions-extend></screen-extend>"#,
    );
    write(
        "suitetest/template/AppList.qvt.fancy",
        r#"<div class="suite">${html(suite.title)}: ${suite.items.map((item) => item.name + '=' + item.url + '@' + item.component).join(',')}</div>"#,
    );
    write(
        "suitetest/template/AppList.html.fancy",
        r#"<p data-suite>${suite.title} ${suite.items.length}</p>"#,
    );
    let component = crate::context::ComponentInfo {
        name: "suitetest".to_string(),
        version: String::new(),
        location: dir.join("suitetest"),
        depends_on: Vec::new(),
        purposes: Vec::new(),
    };
    let world = World::open_with(crate::context::ExecutionContextFactory::test_context_with_components(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
        vec![component],
    ));
    world.user("plain", None);
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let body = |path: &str| {
        let mut get = request("GET", path);
        get.set_header("authorization", basic("plain"));
        let response = serve_at(&world.factory, get, &root);
        assert_eq!(response.status, 200, "{path}: {}", response.body_text());
        response.body_text()
    };
    let qvt = body("/apps/AppList.qvt");
    assert!(
        qvt.contains(r#"<div class="suite">Test Suite: Alpha=/apps/Alpha@suitetest,Beta=/apps/Beta@suitetest</div>"#),
        "{qvt}"
    );
    assert!(qvt.contains("Other Applications"), "{qvt}");
    assert!(qvt.contains(r#"<div class="m-app-tile-label">Plain</div>"#), "{qvt}");
    assert!(!qvt.contains(r#"<div class="m-app-tile-label">Alpha</div>"#), "{qvt}");
    assert!(!qvt.contains("Empty Suite"), "{qvt}");
    super::qvt::assert_compiles(&["AppList".to_string()], std::slice::from_ref(&qvt));
    let html = body("/apps/AppList");
    assert!(html.contains("<p data-suite>Test Suite 2</p>"), "{html}");
    assert!(html.contains("<span>Plain</span></a>"), "{html}");
    // No tui template: the suite is a titled group of links.
    let tui = body("/apps/AppList.tui");
    for id in [
        "AppListSectionSuite",
        "AppListAppAlpha",
        "AppListAppBeta",
        "AppListSectionOther",
        "AppListAppPlain",
    ] {
        assert!(tui.contains(id), "{id} in {tui}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An app's menu item shows the app's own image: the image of its default subscreen,
/// which the walk reaches but the path does not name, does not replace it. Its title is localized, so a `##` key
/// shows its words.
#[test]
fn menu_items_take_the_image_of_the_named_screen_not_its_default_subscreen() {
    let dir = std::env::temp_dir().join(format!("moqui-menu-image-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/Apps/App")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write(
        "Root.xml",
        r#"<screen require-authentication="false">
            <subscreens default-item="Apps"/>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Root/Apps.xml",
        r#"<screen require-authentication="false">
            <subscreens default-item="List">
                <subscreens-item name="List" menu-include="false" location="{dir}/Root/Apps/List.xml"/>
                <subscreens-item name="App" menu-title="App##Apps" location="{dir}/Root/Apps/App.xml"/>
            </subscreens>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Root/Apps/Restricted.xml",
        r#"<screen require-authentication="true"><widgets/></screen>"#,
    );
    write(
        "Root/Apps/List.xml",
        r#"<screen require-authentication="false"><widgets><render-mode><text type="html"><![CDATA[<#list sri.getMenuItems("/Apps") as item>[${item.name}:${item.title}:${item.image}:${item.imageType}]</#list><#list sri.getMenuItems("/Apps", true) as item>[all:${item.name}]</#list>]]></text></render-mode></widgets></screen>"#,
    );
    write(
        "Root/Apps/App.xml",
        r#"<screen require-authentication="false" menu-image="fa fa-cogs" menu-image-type="icon">
            <subscreens default-item="Dash">
                <subscreens-item name="Dash" location="{dir}/Root/Apps/App/Dash.xml"/>
            </subscreens>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Root/Apps/App/Dash.xml",
        r#"<screen require-authentication="false" menu-image="fa fa-tachometer" menu-image-type="icon"><widgets/></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    let response = serve_at(&world.factory, request("GET", "/Apps/List"), &root);
    let body = response.body_text();
    assert_eq!(response.status, 200, "{body}");
    assert!(body.contains("[App:App:fa fa-cogs:icon]"), "{body}");
    assert!(body.contains("[all:List]") && !body.contains("[List:"), "{body}");
    assert!(!body.contains("[all:Restricted]"), "{body}");
    // A standalone request renders only its last screen, but a built URL resolves with `lastStandalone` 0,
    // so the image is the same.
    let mut standalone = request("GET", "/Apps/List");
    standalone.query.push(("lastStandalone".to_string(), "1".to_string()));
    let response = serve_at(&world.factory, standalone, &root);
    let body = response.body_text();
    assert_eq!(response.status, 200, "{body}");
    assert!(body.contains("[App:App:fa fa-cogs:icon]"), "{body}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The menu data's last entry has the image of the screen it names: at an app's root the target is the app's default
/// subscreen, and its own image shows rather than the app's, which the request's walk takes for it because the path does
/// not name the default. A screen with no image of its own still takes the app's.
#[test]
fn menu_data_takes_the_image_of_a_default_subscreen_at_an_apps_root() {
    let dir = std::env::temp_dir().join(format!("moqui-menu-default-image-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen require-authentication="false" menu-image="sym_o_hub" menu-image-type="icon">
            <subscreens default-item="Home">
                <subscreens-item name="Home" menu-title="Home" location="{dir}/Root/App/Home.xml"/>
                <subscreens-item name="Plain" menu-title="Plain" location="{dir}/Root/App/Plain.xml"/>
            </subscreens>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Root/App/Home.xml",
        r#"<screen require-authentication="false" menu-image="sym_o_dashboard" menu-image-type="icon"><widgets/></screen>"#,
    );
    write(
        "Root/App/Plain.xml",
        r#"<screen require-authentication="false"><widgets/></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    world.user("plain", None);

    let (status, menu) = get_menu(&world, &root, Some("plain"), "/menuData/App");
    assert_eq!(status, 200, "{menu}");
    assert_eq!(menu[0]["name"], "App");
    assert_eq!(menu[0]["image"], "sym_o_hub", "{menu}");
    assert_eq!(menu[1]["name"], "Home");
    assert_eq!(menu[1]["image"], "sym_o_dashboard", "{menu}");
    assert_eq!(menu[1]["imageType"], "icon");

    let (status, menu) = get_menu(&world, &root, Some("plain"), "/menuData/App/Plain");
    assert_eq!(status, 200, "{menu}");
    assert_eq!(menu[1]["name"], "Plain");
    assert_eq!(menu[1]["image"], "sym_o_hub", "{menu}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A path that ends in a transition that answers no screen (a download, a plain redirect) says so, for the shell to leave
/// it to the browser, and is not run; a transition that goes to a screen, and a screen, do not.
#[test]
fn menu_data_says_when_a_path_leaves_the_screens() {
    let (dir, root) = tree("leaves");
    std::fs::write(
        dir.join("Root/App/Open.xml"),
        r#"<screen require-authentication="true" default-menu-title="Open">
            <transition name="download" read-only="true"><actions><script>throw new Error('run')</script></actions>
                <default-response type="none"/></transition>
            <transition name="record" read-only="true"><actions><set field="to" value="/x"/></actions>
                <default-response url="${to}" url-type="plain"/></transition>
            <transition name="other" read-only="true"><actions><set field="to" value="x"/></actions>
                <default-response url="../Needs"/></transition>
            <widgets><label text="open"/></widgets></screen>"#,
    )
    .unwrap();
    let world = World::open("");
    world.user("plain", None);
    let leaves = |path: &str| {
        let (status, menu) = get_menu(&world, &root, Some("plain"), path);
        assert_eq!(status, 200, "{path} {menu}");
        menu.as_array().unwrap().last().unwrap().get("leavesScreen").cloned()
    };
    assert_eq!(leaves("/menuData/App/Open/download"), Some(serde_json::json!(true)));
    assert_eq!(leaves("/menuData/App/Open/record"), Some(serde_json::json!(true)));
    assert_eq!(leaves("/menuData/App/Open/other"), None);
    assert_eq!(leaves("/menuData/App/Open"), None);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `menu-include` as an expression, run per request: the item shows when it is true, is left out when it is false,
/// and still shows when it is the item on the request's path. One that throws is left out and logged. The menu data
/// and the html menu (`sri.getMenuItems`) follow it the same way; `false` stays a literal.
#[test]
fn a_menu_include_expression_shows_or_hides_the_item_per_request() {
    let dir = std::env::temp_dir().join(format!("moqui-menu-include-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen require-authentication="true" default-menu-title="The App">
            <subscreens default-item="Open">
                <subscreens-item name="Open" menu-title="Open" location="{dir}/Root/App/Open.xml"/>
                <subscreens-item name="Gated" menu-title="Gated" location="{dir}/Root/App/Gated.xml"
                        menu-include="ec.user.username == 'admin'"/>
                <subscreens-item name="Throws" menu-title="Throws" location="{dir}/Root/App/Throws.xml"
                        menu-include="noSuchValue.nothing()"/>
                <subscreens-item name="Hidden" menu-title="Hidden" location="{dir}/Root/App/Hidden.xml" menu-include="false"/>
            </subscreens>
            <widgets><subscreens-menu/><subscreens-active/></widgets>
        </screen>"#,
    );
    for name in ["Open", "Gated", "Throws", "Hidden"] {
        write(
            &format!("Root/App/{name}.xml"),
            &format!(
                r#"<screen require-authentication="true"><widgets><label text="{name} page"/></widgets></screen>"#
            ),
        );
    }
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    world.user("admin", None);
    world.user("plain", None);
    let names = |menu: &serde_json::Value| -> Vec<String> {
        menu[0]["subscreens"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["name"].as_str().unwrap().to_string())
            .collect()
    };
    let html = |user: &str| {
        let mut get = request("GET", "/App/Open");
        get.set_header("authorization", basic(user));
        serve_at(&world.factory, get, &root).body_text()
    };

    let lines = Arc::new(Mutex::new(Vec::new()));
    let (plain, admin, on_path, plain_html, admin_html) =
        tracing::subscriber::with_default(crate::testing::LogSubscriber(Arc::clone(&lines)), || {
            (
                get_menu(&world, &root, Some("plain"), "/menuData/App/Open"),
                get_menu(&world, &root, Some("admin"), "/menuData/App/Open"),
                get_menu(&world, &root, Some("plain"), "/menuData/App/Gated"),
                html("plain"),
                html("admin"),
            )
        });
    assert_eq!(plain.0, 200, "{}", plain.1);
    assert_eq!(names(&plain.1), ["Open"], "{}", plain.1);
    assert_eq!(names(&admin.1), ["Gated", "Open"], "{}", admin.1);
    let gated = &admin.1[0]["subscreens"][0];
    assert_eq!(gated["menuInclude"], true, "{gated}");
    // the item on the path shows, for a user whose expression is false, without the menuInclude flag
    assert_eq!(names(&on_path.1), ["Gated", "Open"], "{}", on_path.1);
    let gated = &on_path.1[0]["subscreens"][0];
    assert_eq!(gated["active"], true, "{gated}");
    assert!(gated.get("menuInclude").is_none(), "{gated}");
    // the html menu
    assert!(
        plain_html.contains("/App/Open") && !plain_html.contains("/App/Gated"),
        "{plain_html}"
    );
    assert!(admin_html.contains("/App/Gated"), "{admin_html}");
    for body in [&plain_html, &admin_html] {
        assert!(!body.contains("/App/Throws") && !body.contains("/App/Hidden"), "{body}");
    }
    let logged = lines.lock().unwrap().join("\n");
    let throws = dir.join("Root/App/Throws.xml").to_string_lossy().into_owned();
    assert!(
        logged.contains(&format!("Leaving subscreen Throws [{throws}]")),
        "{logged}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The page and sort of the list being shown stay on its own menu entry and leave a sibling's, though both declare
/// `pageIndex`: a sibling keeps the record id it declares. The menu data and the html menu (`sri.getMenuItems`) the
/// same.
#[test]
fn a_sibling_menu_entry_leaves_out_the_page_of_the_list_shown() {
    let dir = std::env::temp_dir().join(format!("moqui-menu-list-state-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen require-authentication="false" default-menu-title="The App">
            <subscreens default-item="List">
                <subscreens-item name="List" menu-title="List" location="{dir}/Root/App/List.xml"/>
                <subscreens-item name="Other" menu-title="Other" location="{dir}/Root/App/Other.xml"/>
            </subscreens>
            <widgets><render-mode><text type="html"><![CDATA[<#list sri.getMenuItems() as item>[${item.name}|${item.url}]</#list>]]></text></render-mode><subscreens-active/></widgets>
        </screen>"#,
    );
    for name in ["List", "Other"] {
        write(
            &format!("Root/App/{name}.xml"),
            r#"<screen require-authentication="false"><parameter name="recordId"/><parameter name="pageIndex"/><parameter name="orderByField"/><widgets/></screen>"#,
        );
    }
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    world.user("plain", None);
    let query = [("pageIndex", "2"), ("orderByField", "name"), ("recordId", "R1")];

    let mut get = request("GET", "/menuData/App/List");
    get.set_header("authorization", basic("plain"));
    for (name, value) in query {
        get.query.push((name.to_string(), value.to_string()));
    }
    let response = serve_at(&world.factory, get, &root);
    let menu: serde_json::Value = serde_json::from_str(&response.body_text()).unwrap_or_default();
    assert_eq!(response.status, 200, "{menu}");
    let entry = |name: &str| -> String {
        menu[0]["subscreens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name)
            .and_then(|item| item["pathWithParams"].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let list = entry("List");
    assert!(
        list.contains("pageIndex=2") && list.contains("orderByField=name"),
        "{list}"
    );
    let other = entry("Other");
    assert!(other.contains("recordId=R1"), "{other}");
    assert!(
        !other.contains("pageIndex") && !other.contains("orderByField"),
        "{other}"
    );

    let mut get = request("GET", "/App/List");
    for (name, value) in query {
        get.query.push((name.to_string(), value.to_string()));
    }
    let response = serve_at(&world.factory, get, &root);
    let body = response.body_text();
    assert_eq!(response.status, 200, "{body}");
    let item = |name: &str| -> String {
        body.split('[')
            .find_map(|part| part.strip_prefix(&format!("{name}|")))
            .and_then(|rest| rest.split(']').next())
            .unwrap_or_default()
            .to_string()
    };
    let list = item("List");
    assert!(list.contains("pageIndex=2"), "{list} in {body}");
    let other = item("Other");
    assert!(
        other.contains("recordId=R1") && !other.contains("pageIndex"),
        "{other} in {body}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A screen's own condition with no fail-widgets says whether it is offered: false leaves it out of the menu data (with
/// the always-actions of the path run, so the app's appRoot is there) and of the html menu (`sri.getMenuItems`), and a
/// request naming it shows that it is not offered, running none of its actions. One with fail-widgets is offered, and
/// one whose condition fails to evaluate stays in.
#[test]
fn a_screen_condition_leaves_the_screen_out_where_it_is_not_offered() {
    let dir = std::env::temp_dir().join(format!("moqui-menu-condition-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen require-authentication="true" default-menu-title="The App">
            <always-actions><set field="appRoot" value="Here"/></always-actions>
            <subscreens default-item="Open">
                <subscreens-item name="Open" menu-title="Open" location="{dir}/Root/App/Open.xml"/>
                <subscreens-item name="Here" menu-title="Here" location="{dir}/Root/App/Here.xml"/>
                <subscreens-item name="Elsewhere" menu-title="Elsewhere" location="{dir}/Root/App/Elsewhere.xml"/>
                <subscreens-item name="Choosing" menu-title="Choosing" location="{dir}/Root/App/Choosing.xml"/>
                <subscreens-item name="Broken" menu-title="Broken" location="{dir}/Root/App/Broken.xml"/>
            </subscreens>
            <widgets><subscreens-menu/><subscreens-active/></widgets>
        </screen>"#,
    );
    let screen = |name: &str, condition: &str, fail: bool| {
        let condition = if condition.is_empty() {
            String::new()
        } else {
            format!("<condition><expression>{condition}</expression></condition>")
        };
        let fail = if fail {
            "<fail-widgets><label text=\"choosing fail\"/></fail-widgets>"
        } else {
            ""
        };
        write(
            &format!("Root/App/{name}.xml"),
            &format!(
                r#"<screen require-authentication="true" default-menu-title="{name}">{condition}
                    <actions><script>ec.message.addError('{name} actions ran')</script></actions>
                    <widgets><label text="{name} page"/></widgets>{fail}</screen>"#
            ),
        );
    };
    write(
        "Root/App/Open.xml",
        r#"<screen require-authentication="true"><widgets><label text="Open page"/></widgets></screen>"#,
    );
    screen("Here", "appRoot == 'Here'", false);
    screen("Elsewhere", "appRoot == 'Elsewhere'", false);
    screen("Choosing", "appRoot == 'Elsewhere'", true);
    screen("Broken", "noSuchValue.nothing()", false);
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    world.user("plain", None);
    let html = |path: &str| {
        let mut get = request("GET", path);
        get.set_header("authorization", basic("plain"));
        serve_at(&world.factory, get, &root).body_text()
    };

    let (status, menu) = get_menu(&world, &root, Some("plain"), "/menuData/App/Open");
    assert_eq!(status, 200, "{menu}");
    let mut names: Vec<String> = menu[0]["subscreens"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["name"].as_str().unwrap().to_string())
        .collect();
    names.sort();
    assert_eq!(names, ["Broken", "Choosing", "Here", "Open"], "{menu}");
    let page = html("/App/Open");
    assert!(page.contains("/App/Here") && page.contains("/App/Choosing"), "{page}");
    assert!(!page.contains("/App/Elsewhere"), "{page}");
    let direct = html("/App/Elsewhere");
    assert!(direct.contains("Elsewhere is not offered here."), "{direct}");
    assert!(
        !direct.contains("Elsewhere page") && !direct.contains("Elsewhere actions ran"),
        "{direct}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A screen on the path has the group of its own entry among its parent's subscreens, so the drawer, which draws that
/// path entry in its entry's place, keeps it in the run of its group: the item's menu-group over the target's
/// default-menu-group, for the path's screens and the last one alike; a screen in no group has no group.
#[test]
fn a_screen_on_the_path_keeps_the_group_of_its_menu_entry() {
    let dir = std::env::temp_dir().join(format!("moqui-menu-group-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App/Section")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    write(
        "Root/App.xml",
        r#"<screen require-authentication="false" default-menu-title="The App">
            <subscreens default-item="Plain">
                <subscreens-item name="Section" menu-title="Section" menu-group="Work" location="{dir}/Root/App/Section.xml"/>
                <subscreens-item name="Plain" menu-title="Plain" location="{dir}/Root/App/Plain.xml"/>
            </subscreens>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Root/App/Section.xml",
        r#"<screen require-authentication="false" default-menu-title="Section" default-menu-group="Other">
            <subscreens default-item="Leaf">
                <subscreens-item name="Leaf" menu-title="Leaf" location="{dir}/Root/App/Section/Leaf.xml"/>
            </subscreens>
            <widgets><subscreens-active/></widgets>
        </screen>"#,
    );
    write(
        "Root/App/Section/Leaf.xml",
        r#"<screen require-authentication="false" default-menu-group="Leaves"><widgets/></screen>"#,
    );
    write(
        "Root/App/Plain.xml",
        r#"<screen require-authentication="false"><widgets/></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    world.user("plain", None);
    let sibling = |entry: &serde_json::Value, name: &str| -> serde_json::Value {
        entry["subscreens"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["name"] == name)
            .cloned()
            .unwrap_or_default()
    };

    let (status, menu) = get_menu(&world, &root, Some("plain"), "/menuData/App/Section/Leaf");
    assert_eq!(status, 200, "{menu}");
    assert_eq!(sibling(&menu[0], "Section")["group"], "Work", "{menu}");
    assert_eq!(menu[1]["name"], "Section", "{menu}");
    assert_eq!(menu[1]["group"], "Work", "{menu}");
    assert_eq!(sibling(&menu[1], "Leaf")["group"], "Leaves", "{menu}");
    assert_eq!(menu[2]["name"], "Leaf", "{menu}");
    assert_eq!(menu[2]["group"], "Leaves", "{menu}");

    let (status, menu) = get_menu(&world, &root, Some("plain"), "/menuData/App/Plain");
    assert_eq!(status, 200, "{menu}");
    assert_eq!(menu[1]["name"], "Plain", "{menu}");
    assert!(menu[1].get("group").is_none(), "{menu}");
    assert!(sibling(&menu[0], "Plain").get("group").is_none(), "{menu}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A screen's help documents are in the menu data at its own level, each with the path of the screen whose `screenDoc`
/// sends it, so the shell's help on a subscreen (a detail screen's tab) also lists the documents of the screens above.
#[test]
fn menu_data_lists_the_documents_of_each_level_with_the_path_that_sends_them() {
    use moqui_lib::object::Value;
    let (dir, root) = tree("docs");
    let world = World::open("");
    world.user("admin", Some("ADMIN"));
    let doc = |screen: &str, title: &str, file: &str, text: &str| {
        std::fs::write(dir.join(file), text).unwrap();
        let mut row = world.facade.make_value("moqui.screen.ScreenDocument").unwrap();
        row.set(
            "screenLocation",
            Value::string(dir.join(screen).to_string_lossy().into_owned()),
        );
        row.set("docIndex", Value::I64(100));
        row.set("docTitle", Value::string(title));
        row.set(
            "docLocation",
            Value::string(dir.join(file).to_string_lossy().into_owned()),
        );
        row.create(&world.facade).unwrap();
    };
    doc("Root/App.xml", "App guide", "AppGuide.html", "<h2>The app</h2>");
    doc(
        "Root/App/Open.xml",
        "Open help",
        "OpenHelp.html",
        "<h2>The open screen</h2>",
    );

    let (status, menu) = get_menu(&world, &root, Some("admin"), "/menuData/App/Open");
    assert_eq!(status, 200, "{menu}");
    assert_eq!(
        menu[0]["screenDocList"],
        serde_json::json!([{"title": "App guide", "index": 100, "path": "/App"}]),
        "{menu}"
    );
    let last = menu.as_array().unwrap().last().unwrap();
    assert_eq!(
        last["screenDocList"],
        serde_json::json!([{"title": "Open help", "index": 100, "path": "/App/Open"}]),
        "{menu}"
    );
    // each path's screenDoc sends its own screen's document
    let send = |path: &str| {
        let mut get = request("GET", path);
        get.query.push(("docIndex".to_string(), "100".to_string()));
        get.set_header("authorization", basic("admin"));
        serve_at(&world.factory, get, &root).body_text()
    };
    assert!(send("/App/screenDoc").contains("The app"));
    assert!(send("/App/Open/screenDoc").contains("The open screen"));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Each level of the menu data names the subscreen it opens with, as this user has it with these parameters, and whether a
/// condition chose it, by which the browser takes the answer of a record's own screen as the tab it shows. The terminal's page of
/// a screen with `update-in-place` names the paths that open it. A condition that fails leaves that level without one.
#[test]
fn each_level_of_the_menu_data_names_its_default_subscreen() {
    let dir = std::env::temp_dir().join(format!("moqui-menu-defaults-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/App")).unwrap();
    let base = dir.to_string_lossy().into_owned();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text.replace("{dir}", &base)).unwrap();
    write("Root.xml", ROOT);
    let over = |condition: &str| {
        format!(
            r#"<screen require-authentication="false"><subscreens default-item="Main">{condition}
                <subscreens-item name="Main" location="{{dir}}/Root/Page.xml"/><subscreens-item name="Files" location="{{dir}}/Root/Page.xml"/>
            </subscreens><widgets><subscreens-active/></widgets></screen>"#
        )
    };
    write(
        "Root/App.xml",
        r#"<screen require-authentication="false" default-menu-title="The App"><subscreens default-item="Task"/><widgets><subscreens-active/></widgets></screen>"#,
    );
    write("Root/App/Task.xml", &over(""));
    write(
        "Root/App/Own.xml",
        &over(r#"<conditional-default condition="kind == 'b'" item="Files"/>"#),
    );
    write(
        "Root/App/Bad.xml",
        &over(r#"<conditional-default condition="(() => { throw new Error('no kind') })()" item="Files"/>"#),
    );
    write(
        "Root/Page.xml",
        r#"<screen require-authentication="false" update-in-place="true"><widgets><label text="page"/></widgets></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = World::open("");
    world.user("plain", None);
    let get = |path: &str, query: &[(&str, &str)]| -> serde_json::Value {
        let mut asked = request("GET", path);
        asked.set_header("authorization", basic("plain"));
        for (name, value) in query {
            asked.query.push((name.to_string(), value.to_string()));
        }
        let response = serve_at(&world.factory, asked, &root);
        let body = response.body_text();
        assert_eq!(response.status, 200, "{path}: {body}");
        serde_json::from_str(&body).unwrap()
    };
    let defaults = |path: &str, query: &[(&str, &str)]| -> Vec<(serde_json::Value, bool)> {
        let menu = get(path, query);
        let level = |entry: &serde_json::Value| {
            (
                entry.get("defaultSubscreen").cloned().unwrap_or_default(),
                entry["defaultConditional"] == true,
            )
        };
        menu.as_array().unwrap().iter().map(level).collect()
    };
    let (task, main, files, none) = (
        serde_json::json!("Task"),
        serde_json::json!("Main"),
        serde_json::json!("Files"),
        serde_json::Value::Null,
    );
    let last = (none.clone(), false);
    // also where the page is another tab, and where the path names none
    for path in ["/menuData/App/Task/Main", "/menuData/App/Task/Files", "/menuData/App"] {
        assert_eq!(
            defaults(path, &[]),
            [(task.clone(), false), (main.clone(), false), last.clone()],
            "{path}"
        );
    }
    let own = |default: &serde_json::Value| [(task.clone(), false), (default.clone(), true), last.clone()];
    assert_eq!(defaults("/menuData/App/Own/Main", &[]), own(&main));
    assert_eq!(defaults("/menuData/App/Own/Main", &[("kind", "b")]), own(&files));
    assert_eq!(
        defaults("/menuData/App/Bad/Main", &[]),
        [(task.clone(), false), last.clone(), last.clone()]
    );

    let opened_from = |path: &str, query: &[(&str, &str)]| {
        let page = get(&format!("{path}.tui"), query);
        page["screen"].get("openedFrom").cloned().unwrap_or_default()
    };
    let from = |path: &str, conditional: bool| serde_json::json!({ "path": path, "conditional": conditional });
    assert_eq!(
        opened_from("/App/Task/Main", &[]),
        serde_json::json!([from("/App/Task", false), from("/App", false)])
    );
    assert_eq!(opened_from("/App/Task/Files", &[]), none);
    assert_eq!(
        opened_from("/App/Own/Main", &[]),
        serde_json::json!([from("/App/Own", true)])
    );
    assert_eq!(opened_from("/App/Own/Main", &[("kind", "b")]), none);
    assert_eq!(opened_from("/App/Bad/Main", &[]), none);
    let _ = std::fs::remove_dir_all(&dir);
}
