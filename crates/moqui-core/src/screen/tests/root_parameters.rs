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

//! The page parameters of an app root (`screen/root_parameters.rs`): an app root with an optional one stays in the shell,
//! its forms, Clear and saved finds carry the value in each render mode, a request may name it in its header, the client
//! is told it, and a write under a root that asks for it names it, once.

use std::path::PathBuf;

use moqui_lib::object::Value;
use serde_json::Value as Json;

use super::forms::form_post;
use super::{basic, request, World};
use crate::screen::{serve_at, PAGE_PARAMETERS_HEADER};
use crate::web::{WebRequest, WebResponse};

const ROOT: &str = r#"<screen require-authentication="false">
    <transition name="menuData" read-only="true" allow-extra-path="true"><actions><script><![CDATA[
        const menuDataList = sri.getMenuData(sri.getScreenUrlInfo().extraPathNameList)
        if (menuDataList != null) ec.web.sendJsonResponse(menuDataList)
    ]]></script></actions><default-response type="none" save-parameters="true"/></transition>
    <transition name="shellData" read-only="true"><actions><script>ec.web.sendJsonResponse(sri.getShellData())</script></actions>
        <default-response type="none"/></transition>
    <subscreens default-item="apps"/>
    <widgets><subscreens-active/></widgets>
</screen>"#;

/// An app of houses: Bob is in two, `nobody` in none. The root settles which one a page is of, and a write names it.
const HOUSES: &str = r#"<screen default-menu-title="Houses">
    <parameter name="houseId" required-on-write="houseIds.length &gt; 0"/>
    <parameter name="peek"/>
    <always-actions><script>
        houseIds = ec.user.username === 'nobody' ? [] : ['H1', 'H2']
        houseId = houseIds.includes(houseId) ? houseId : (houseIds[0] || null)
        ran = houseId
    </script></always-actions>
    <subscreens default-item="Find"/>
    <widgets><subscreens-active/></widgets>
</screen>"#;

const FIND: &str = r#"<screen default-menu-title="Find">
    <transition name="look" read-only="true"><actions><script>ec.web.sendJsonResponse({houseId: houseId, asked: ec.web.parameters.houseId || null})</script></actions>
        <default-response type="none"/></transition>
    <transition name="schedule" read-only="true"><actions><script>ec.web.sendJsonResponse({schedule: sri.getFormListFindScreenScheduled('HF1')})</script></actions>
        <default-response type="none"/></transition>
    <transition name="save"><actions><script>ec.message.addMessage('saved in ' + houseId)</script></actions><default-response url="."/></transition>
    <actions><script>rows = [{a: 'A1'}]</script></actions>
    <widgets>
        <form-single name="Plain" transition="save"><field name="note"><default-field><text-line/></default-field></field></form-single>
        <form-single name="Own" transition="save"><field name="houseId"><default-field><hidden/></default-field></field></form-single>
        <form-list name="Rows" list="rows" header-dialog="true" saved-finds="true" select-columns="true" skip-form="true">
            <field name="a"><header-field title="Col A"><text-find/></header-field><default-field><display/></default-field></field>
        </form-list>
    </widgets>
</screen>"#;

/// A page of one room, whose links leave the room or name another.
const ROOM: &str = r#"<screen default-menu-title="Room">
    <parameter name="roomId"/><parameter name="tab"/>
    <transition name="leave"><actions><set field="isLeft" value="Y"/></actions><default-response url="." parameter-map="{roomId:null}"/></transition>
    <transition name="rooms"><default-response url="../Room" parameter-map="{roomId:null, tab:'list'}"/></transition>
    <actions><set field="next" from="null"/></actions>
    <widgets>
        <link id="Stay" url="." text="Stay" link-type="anchor" parameter-map="{tab:'about'}"/>
        <link id="Leave" url="." text="Leave" link-type="anchor" parameter-map="{roomId:null, tab:'left', houseId:null}"/>
        <link id="Next" url="." text="Next" link-type="anchor" parameter-map="{roomId:next?.roomId, tab:'next'}"/>
        <link id="Named" url="." text="Named" link-type="anchor" parameter-map="{tab:'named'}"><parameter name="roomId" from="next"/></link>
        <link id="Rooms" url="rooms" text="Rooms" link-type="anchor"/>
    </widgets>
</screen>"#;

struct Site {
    dir: PathBuf,
    root: String,
    world: World,
}

impl Site {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("moqui-root-parameters-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("Root/apps/houses")).unwrap();
        let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
        write("Root.xml", ROOT);
        write(
            "Root/apps.xml",
            r#"<screen default-menu-title="Applications"><subscreens default-item="houses"/><widgets><subscreens-active/></widgets></screen>"#,
        );
        write("Root/apps/houses.xml", HOUSES);
        write("Root/apps/houses/Find.xml", FIND);
        write("Root/apps/houses/Room.xml", ROOM);
        // another app: what a page of the houses was opened for is nothing to it
        write(
            "Root/apps/plain.xml",
            r#"<screen default-menu-title="Plain">
                <transition name="look" read-only="true"><actions><script>ec.web.sendJsonResponse({asked: ec.web.parameters.houseId || null, houseId: ec.context.get('houseId') || null, tab: ec.context.get('tab') || null})</script></actions>
                    <default-response type="none"/></transition>
                <transition name="keep" read-only="true"><default-response type="none" save-parameters="true"/></transition>
                <widgets><label text="plain"/></widgets></screen>"#,
        );
        let world = World::open("");
        world.user("bob", None);
        world.user("nobody", None);
        let root = dir.join("Root.xml").to_string_lossy().into_owned();
        Self { dir, root, world }
    }

    fn send(&self, username: &str, mut request: WebRequest, page: Option<&str>) -> WebResponse {
        request.set_header("authorization", basic(username));
        if let Some(page) = page {
            request.set_header(PAGE_PARAMETERS_HEADER, page);
        }
        serve_at(&self.world.factory, request, &self.root)
    }

    fn get(&self, path: &str, query: &[(&str, &str)], page: Option<&str>) -> WebResponse {
        let mut get = request("GET", path);
        get.query = query
            .iter()
            .map(|(name, value)| ((*name).to_string(), (*value).to_string()))
            .collect();
        let response = self.send("bob", get, page);
        assert_eq!(response.status, 200, "{path}: {}", response.body_text());
        response
    }

    fn json(&self, path: &str, query: &[(&str, &str)], page: Option<&str>) -> Json {
        serde_json::from_str(&self.get(path, query, page).body_text()).unwrap()
    }

    /// A post of the `save` transition as a client's: the status, and the messages and errors of the answer together.
    fn save(&self, username: &str, body: &str, page: Option<&str>) -> (u16, String) {
        let mut post = form_post("/apps/houses/Find/save", body);
        post.set_header("accept", "application/json");
        let response = self.send(username, post, page);
        let answer: Json = serde_json::from_str(&response.body_text()).unwrap_or(Json::Null);
        (response.status, format!("{}{}", answer["messages"], answer["errors"]))
    }

    /// What Bob's session is answered at `path` with this header, one request after another in one session.
    fn in_session(&self, session: &mut Option<String>, mut request: WebRequest, page: Option<&str>) -> WebResponse {
        request.session_cookie.clone_from(session);
        request.set_header("sec-fetch-site", "same-origin");
        request.set_header("sec-fetch-dest", "empty");
        let response = self.send("bob", request, page);
        if let Some(cookie) = super::header_value(&response, "Set-Cookie") {
            let pair = cookie.split(';').next().unwrap();
            *session = pair.split_once('=').map(|(_, value)| value.to_string());
        }
        response
    }

    fn saved_find(&self) {
        for (entity, fields) in [
            (
                "moqui.screen.form.FormListFind",
                [
                    ("formListFindId", "HF1"),
                    ("description", "Mine"),
                    ("formLocation", "x"),
                ]
                .as_slice(),
            ),
            (
                "moqui.screen.form.FormListFindUser",
                [("formListFindId", "HF1"), ("userId", "bob")].as_slice(),
            ),
        ] {
            let mut row = self.world.facade.make_value(entity).unwrap();
            for (name, value) in fields {
                row.set(*name, Value::string(*value));
            }
            if entity.ends_with("Find") {
                let location = format!(
                    "{}.form_list$Rows",
                    self.dir.join("Root/apps/houses/Find.xml").display()
                );
                row.set("formLocation", Value::string(location));
            }
            row.create(&self.world.facade).unwrap();
        }
    }
}

impl Drop for Site {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn the_shell_keeps_a_root_with_an_optional_parameter_and_names_it() {
    let site = Site::new("shell");
    let data = site.json("/shellData", &[], None);
    let app = |name: &str| {
        let apps = data["apps"].as_array().unwrap();
        apps.iter()
            .find(|app| app["name"] == name)
            .cloned()
            .unwrap_or_else(|| panic!("{name}: {data}"))
    };
    // `peek` marks the request alone, so it is not one of the page's
    assert_eq!(app("houses")["pageParameters"], serde_json::json!(["houseId"]));
    assert!(app("plain").get("pageParameters").is_none());
}

#[test]
fn a_request_names_the_page_parameter_in_its_header_for_the_root_that_declares_it() {
    let site = Site::new("header");
    let look = |path: &str, query: &[(&str, &str)], page: Option<&str>| site.json(path, query, page);
    let find = "/apps/houses/Find/look";
    assert_eq!(look(find, &[], Some("houseId=H2"))["houseId"], "H2");
    // it is among the request's parameters, and what the request says itself goes before it
    assert_eq!(look(find, &[], Some("houseId=H2"))["asked"], "H2");
    assert_eq!(look(find, &[("houseId", "H1")], Some("houseId=H2"))["houseId"], "H1");
    assert_eq!(look(find, &[("houseId", "")], Some("houseId=H2"))["houseId"], "H2");
    // the root's always-actions have the last word
    assert_eq!(look(find, &[], Some("houseId=H9"))["houseId"], "H1");
    // no other name, and nothing for a root that declares none
    let plain = look("/apps/plain/look", &[], Some("houseId=H2"));
    assert_eq!(
        plain,
        serde_json::json!({ "asked": null, "houseId": null, "tab": null })
    );
}

#[test]
fn the_menu_data_tells_the_client_what_the_page_is_opened_for() {
    let site = Site::new("menu");
    site.saved_find();
    let told = |query: &[(&str, &str)], page: Option<&str>| {
        let response = site.get("/menuData/apps/houses/Find", query, page);
        let body: Json = serde_json::from_str(&response.body_text()).unwrap();
        let header = response.header(PAGE_PARAMETERS_HEADER).unwrap_or("none").to_string();
        (header, body.as_array().unwrap().last().cloned().unwrap())
    };
    // the root's own when the address says none, and in the links of the menu
    let (header, last) = told(&[], None);
    assert_eq!(header, "houseId=H1");
    assert_eq!(last["pathWithParams"], "/apps/houses/Find?houseId=H1", "{last}");
    assert_eq!(
        last["savedFinds"][0]["pathWithParams"], "/apps/houses/Find?formListFindId=HF1&houseId=H1",
        "{last}"
    );
    assert_eq!(told(&[("houseId", "H2")], None).0, "houseId=H2");
    assert_eq!(told(&[], Some("houseId=H2")).0, "houseId=H2");
    // one the root does not take is not in the links either
    let (header, last) = told(&[("houseId", "H9")], None);
    assert_eq!(header, "houseId=H1");
    assert_eq!(last["pathWithParams"], "/apps/houses/Find?houseId=H1", "{last}");
    let plain = site.get("/menuData/apps/plain", &[], Some("houseId=H2"));
    assert_eq!(plain.header(PAGE_PARAMETERS_HEADER), None);
}

#[test]
fn a_write_names_the_page_parameter_once_where_its_root_asks_for_it() {
    let site = Site::new("write");
    let again = "Open this page again";
    for (body, page) in [
        ("houseId=H2", None),
        ("note=a", Some("houseId=H2")),
        ("houseId=H2", Some("houseId=H2")),
    ] {
        let (status, said) = site.save("bob", body, page);
        assert!(
            status == 200 && said.contains("saved in H2"),
            "{body} {page:?}: {status} {said}"
        );
    }
    // none, though the root would settle on one; and two that differ, in the body or the header
    for (body, page) in [
        ("note=a", None),
        ("houseId=", None),
        ("houseId=H1", Some("houseId=H2")),
        ("houseId=H1&houseId=H2", None),
    ] {
        let (_, said) = site.save("bob", body, page);
        assert!(
            said.contains(again) && !said.contains("saved in"),
            "{body} {page:?}: {said}"
        );
    }
    // the condition: a person with no house writes with none
    let (status, said) = site.save("nobody", "note=a", None);
    assert!(status == 200 && said.contains("saved in"), "{status} {said}");
}

/// The root settles on another value for a read; a write that names one it did not take is not saved under that.
#[test]
fn a_write_for_what_the_user_no_longer_has_is_not_made_for_another() {
    let site = Site::new("gone");
    for (user, body, page) in [
        ("bob", "houseId=H9", None),
        ("bob", "note=a", Some("houseId=H9")),
        ("nobody", "houseId=H1", None),
    ] {
        let (_, said) = site.save(user, body, page);
        assert!(
            said.contains("Open this page again") && !said.contains("saved in"),
            "{user} {body} {page:?}: {said}"
        );
    }
}

/// A response may save its request's parameters for the session's next request, as the menu data does, and that may be
/// another tab's: each request is of what it names itself, in its header here, and one that names none has none.
#[test]
fn what_one_tab_was_opened_for_does_not_reach_the_next_request_of_another() {
    let site = Site::new("tabs");
    let mut session = None;
    let mut after_the_other_tab = |saves: &str, next: WebRequest, page: Option<&str>| {
        let mut first = request("GET", saves);
        first.query = vec![("houseId".into(), "H2".into()), ("tab".into(), "two".into())];
        assert_eq!(site.in_session(&mut session, first, None).status, 200, "{saves}");
        let response = site.in_session(&mut session, next, page);
        let header = response.header(PAGE_PARAMETERS_HEADER).map(str::to_string);
        (serde_json::from_str::<Json>(&response.body_text()).unwrap(), header)
    };
    let look = |app: &str| request("GET", &format!("/apps/{app}/look"));
    let save = || {
        let mut post = form_post("/apps/houses/Find/save", "note=a");
        post.set_header("accept", "application/json");
        post
    };
    // the menu data of a page of the app, and an answer of an app that knows no houses
    for saves in ["/menuData/apps/houses/Find", "/apps/plain/keep"] {
        let (read, _) = after_the_other_tab(saves, look("houses/Find"), Some("houseId=H1"));
        assert_eq!(read, serde_json::json!({ "houseId": "H1", "asked": "H1" }), "{saves}");
        let (read, _) = after_the_other_tab(saves, look("houses/Find"), None);
        assert_eq!(read["asked"], Json::Null, "{saves}");
        let (_, told) = after_the_other_tab(saves, request("GET", "/menuData/apps/houses/Find"), None);
        assert_eq!(told.as_deref(), Some("houseId=H1"), "{saves}");
        let (saved, _) = after_the_other_tab(saves, save(), Some("houseId=H1"));
        assert!(
            saved["messages"].to_string().contains("saved in H1"),
            "{saves}: {saved}"
        );
        let (refused, _) = after_the_other_tab(saves, save(), None);
        assert!(
            refused.to_string().contains("Open this page again"),
            "{saves}: {refused}"
        );
    }
    // nor is the page of an app that knows no houses told one, though what else was saved goes on as ever
    let (plain, _) = after_the_other_tab("/menuData/apps/houses/Find", look("plain"), None);
    assert_eq!(
        plain,
        serde_json::json!({ "asked": null, "houseId": null, "tab": "two" })
    );
}

/// A find is scheduled for the value of its page, and shown as scheduled on the pages of that value.
#[test]
fn a_scheduled_find_keeps_what_its_page_was_opened_for() {
    let site = Site::new("scheduled");
    site.saved_find();
    let body = "houseId=H2&formListFindId=HF1&ScheduleFind=Y&screenPath=/apps/houses/Find&cronSelected=0+0+6+*+*+%3F";
    let response = site.send("bob", form_post("/apps/houses/Find/formSaveFind", body), None);
    assert!(response.status < 400, "{}", response.body_text());
    let scheduled = site.world.facade.find("moqui.screen.ScreenScheduled").unwrap();
    let scheduled = scheduled.eq("formListFindId", Value::string("HF1")).list().unwrap();
    let kept: Vec<_> = scheduled
        .into_values()
        .iter()
        .map(|row| moqui_lib::object::to_plain_string(row.get("pageParameters").unwrap()))
        .collect();
    assert_eq!(kept, ["houseId=H2"]);
    let shown = |page| site.json("/apps/houses/Find/schedule", &[], Some(page))["schedule"].clone();
    assert_eq!(shown("houseId=H2")["cronExpression"], "0 0 6 * * ?");
    assert_eq!(shown("houseId=H1"), Json::Null);
}

#[test]
fn the_forms_clear_and_saved_finds_of_a_page_carry_what_it_was_opened_for() {
    let site = Site::new("forms");
    site.saved_find();
    let asked = [("houseId", "H2"), ("a", "A")];
    let saved_find = "formListFindId=HF1&houseId=H2";
    let clear_find = "formListFindId=_clear&houseId=H2";

    // html: hidden inputs, once in the form that has a field of the name
    let html = site
        .get("/apps/houses/Find", &asked, None)
        .body_text()
        .replace("&amp;", "&");
    let forms: Vec<&str> = html
        .split("<form")
        .skip(1)
        .map(|text| text.split("</form>").next().unwrap())
        .collect();
    let input = r#"name="houseId" value="H2""#;
    assert!(forms.len() >= 5, "{html}");
    for form in &forms {
        assert_eq!(form.matches("name=\"houseId\"").count(), 1, "{form}");
        assert!(form.contains(input) || form.contains("value=\"H2\""), "{form}");
    }
    assert!(html.contains(saved_find) && html.contains(clear_find), "{html}");

    // qvt: the first values of each form
    let qvt = site.get("/apps/houses/Find.qvt", &asked, None).body_text();
    let qvt = qvt.replace("&amp;", "&").replace("&quot;", "\"").replace("&#39;", "'");
    let initial: Vec<&str> = qvt
        .split(":fields-initial=")
        .skip(1)
        .map(|text| text.split('>').next().unwrap())
        .collect();
    assert!(initial.len() >= 4, "{qvt}");
    for values in &initial {
        assert!(values.contains("houseId") && values.contains("H2"), "{values}\n{qvt}");
    }
    assert!(qvt.contains(saved_find) && qvt.contains(clear_find), "{qvt}");

    // tui: the hidden values and the finds, and the client is told as the menu data tells the browser
    let tui = site.get("/apps/houses/Find.tui", &asked, None);
    assert_eq!(tui.header(PAGE_PARAMETERS_HEADER), Some("houseId=H2"));
    let tui = tui.body_text();
    assert!(tui.contains(r#""hidden":[{"name":"houseId","value":"H2"}]"#), "{tui}");
    assert!(tui.contains(saved_find) && tui.contains(clear_find), "{tui}");
}

/// A null in a link's `parameter-map` takes the parameter off, in each render mode, in a link through a transition that
/// only names a screen and in a response. A name that the map does not have is filled from the context, and so is a
/// `<parameter>` element that has no value. What the page is of stays in a link.
#[test]
fn a_null_in_a_parameter_map_takes_the_parameter_off() {
    let site = Site::new("nulls");
    let asked = [("houseId", "H2"), ("roomId", "R1")];
    for path in ["Room", "Room.qvt", "Room.tui"] {
        let page = site.get(&format!("/apps/houses/{path}"), &asked, None).body_text();
        let page = page.replace("&amp;", "&");
        let query_of = |tab: &str| {
            let end = format!("tab={tab}");
            let found = page
                .split('"')
                .find(|text| text.contains("/Room?") && text.contains(&end))
                .unwrap_or_else(|| panic!("{path} {tab}: {page}"));
            let mut names: Vec<&str> = found.split_once('?').unwrap().1.split('&').collect();
            names.sort_unstable();
            names.join("&")
        };
        assert_eq!(query_of("about"), "houseId=H2&roomId=R1&tab=about", "{path}");
        assert_eq!(query_of("left"), "houseId=H2&tab=left", "{path}");
        assert_eq!(query_of("next"), "houseId=H2&tab=next", "{path}");
        assert_eq!(query_of("named"), "houseId=H2&roomId=R1&tab=named", "{path}");
        assert_eq!(query_of("list"), "houseId=H2&tab=list", "{path}");
    }

    let mut post = form_post("/apps/houses/Room/leave", "houseId=H2&roomId=R1");
    post.set_header("accept", "application/json");
    let answer: Json = serde_json::from_str(&site.send("bob", post, None).body_text()).unwrap();
    let shown = &answer["screenParameters"];
    assert_eq!(shown["houseId"], "H2", "{answer}");
    assert_eq!(shown["roomId"].as_str().unwrap_or(""), "", "{answer}");
}
