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

//! A list's views in a signed-in user's page, and the requests for the rows of one ([`crate::screen::list_rows`]).

use std::cell::RefCell;

use moqui_lib::object::Value;

use super::{request, World};
use crate::screen::serve_at;

const CONF: &str = "<moqui-conf><artifact-execution-facade><artifact-execution type=\"AT_XML_SCREEN\" \
    authz-enabled=\"true\"/></artifact-execution-facade></moqui-conf>";

/// The page opens at the view of its address, else at the one the user chose last, else at the first, and a choice the list
/// no longer has is none. A request for another view's rows runs the screen as its user may and only reads: an action that
/// writes is refused, the address is not on the screen history and a message waiting for the next page still waits.
#[test]
fn a_view_is_the_users_and_reading_its_rows_changes_nothing() {
    let world = World::open(CONF);
    let dir = std::env::temp_dir().join(format!("moqui-list-rows-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        r#"<screen require-authentication="false"><subscreens/><widgets><subscreens-active/></widgets></screen>"#,
    )
    .unwrap();
    let items = dir.join("Root/Items.xml");
    std::fs::write(
        &items,
        r#"<screen>
            <actions>
                <script>if (ec.web.parameters.write) {
                    ec.artifactExecution.disableAuthz()
                    ec.entity.makeValue("moqui.basic.EnumerationType").setFields({enumTypeId: "RowsSpec" + ec.web.parameters.write, description: "x"}, true, null, null).create()
                }</script>
                <entity-find-one entity-name="moqui.security.UserAccount" value-field="shownUser"><field-map field-name="username" value="ann"/></entity-find-one>
                <set field="part" value="Two"/>
                <set field="itemList" from="[{itemId: 'I1', parentId: null, stage: 'todo'}, {itemId: 'I2', parentId: 'I1', stage: 'done'}]"/>
            </actions>
            <widgets><form-list name="Items" list="itemList" skip-form="true" paginate="false">
                <view-board group-field="stage"/><view-tree parent-field="parentId"/>
                <field name="itemId"><default-field><display/></default-field></field>
            </form-list><form-list name="Items${part}" list="itemList" skip-form="true" paginate="false">
                <view-board group-field="stage"/>
                <field name="itemId"><default-field><display/></default-field></field>
            </form-list></widgets>
        </screen>"#,
    )
    .unwrap();
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    world.user("ann", Some("VIEWERS"));
    world.user("bob", None);
    world.allow_screen("VIEWERS", &items.to_string_lossy());
    let session = |username: &str| {
        let context = world.factory.new_context();
        let _entered = context.enter();
        let _request = crate::user::session::RequestSessionScope::begin();
        let guard = crate::user::bind(&world.factory, None, None, false).unwrap();
        crate::user::login_user(username, "secret").unwrap();
        crate::user::session::add_flash_message("Saved");
        crate::user::session::flush_dirty(&world.factory).unwrap();
        let cookie = crate::user::format_session_cookie(&guard.session_id(), false).unwrap();
        let pair = cookie.split(';').next().unwrap();
        pair.split_once('=').unwrap().1.to_string()
    };
    let (ann, bob) = (session("ann"), session("bob"));
    let in_session = |body: &dyn Fn()| {
        let context = world.factory.new_context();
        let _entered = context.enter();
        let _request = crate::user::session::RequestSessionScope::begin();
        let _guard = crate::user::bind(&world.factory, Some(&ann), None, false).unwrap();
        body();
    };
    let prefer = |view: &str| {
        in_session(&|| crate::user::set_preference("LIST_VIEW_/Items#Items", Some(view)).unwrap());
    };
    let get = |cookie: &str, query: &[(&str, &str)]| {
        let mut asked = request("GET", "/Items.qvt");
        asked.session_cookie = Some(cookie.to_string());
        for (name, value) in query {
            asked.query.push(((*name).to_string(), (*value).to_string()));
        }
        serve_at(&world.factory, asked, &root)
    };
    // as the client sends a find too long for an address
    let post = |body: &str| {
        let mut asked = request("POST", "/Items.qvt");
        asked.session_cookie = Some(ann.clone());
        let token = RefCell::new(String::new());
        in_session(&|| {
            token.replace(crate::user::session::csrf_token().unwrap());
        });
        asked.set_header("content-type", "application/x-www-form-urlencoded");
        asked.set_header("x-csrf-token", token.into_inner());
        asked.body = body.as_bytes().to_vec();
        serve_at(&world.factory, asked, &root)
    };
    let written = |id: &str| {
        let context = world.factory.new_context();
        let _entered = context.enter();
        let _authz = context.disable_authz();
        let found = world.facade.find("moqui.basic.EnumerationType").unwrap();
        found.eq("enumTypeId", Value::string(id)).one().unwrap().is_some()
    };

    // the rows first, so what the page itself leaves in the session is not there yet
    let rows = get(&ann, &[("moquiListRows", "Items.tree")]);
    assert_eq!(rows.status, 200, "{}", rows.body_text());
    assert_eq!(rows.header("X-Moqui-Qvt"), Some("merged-fragment"));
    assert_eq!(rows.header("Cache-Control"), Some("private, no-store"));
    assert!(
        rows.body_text().starts_with("<m-list-view-rows view=\"tree\""),
        "{}",
        rows.body_text()
    );
    let refused = get(&ann, &[("moquiListRows", "Items.tree"), ("write", "A")]);
    assert_eq!(refused.status, 400, "{}", refused.body_text());
    assert!(refused.body_text().contains("tree view"), "{}", refused.body_text());
    assert!(!written("RowsSpecA"));
    let refused = post("moquiListRows=Items.tree&write=A");
    assert_eq!(refused.status, 400, "{}", refused.body_text());
    assert!(!written("RowsSpecA"));
    let posted = post("moquiListRows=Items.tree");
    assert_eq!((posted.status, posted.body_text()), (200, rows.body_text()));
    // what the rows were made of is watched for the tab that asked, and they can be looked at again (docs/logic/Entity-Watch.md)
    for check in [None, Some("1")] {
        let mut asked = request("GET", "/Items.qvt");
        asked.session_cookie = Some(ann.clone());
        asked
            .query
            .push(("moquiListRows".to_string(), "Items.tree".to_string()));
        asked.set_header(crate::watch::TAB_HEADER, "tab;;p1;1");
        if let Some(check) = check {
            asked.set_header("X-Moqui-Watch-Check", check);
        }
        let watched = serve_at(&world.factory, asked, &root);
        assert_eq!(watched.header(crate::watch::WATCHED_HEADER), Some("1"));
        assert_eq!(watched.body_text(), rows.body_text());
        assert_eq!(world.facade.watches().stats().records, 1);
    }
    // a list is known by the name it has in the page
    let named = get(&ann, &[("moquiListRows", "ItemsTwo.board")]).body_text();
    assert!(named.contains("I1") && named.contains("v-slot:card_1"), "{named}");
    let denied = get(&bob, &[("moquiListRows", "Items.tree")]);
    assert_eq!(denied.status, get(&bob, &[]).status);
    assert!(!denied.body_text().contains("I1"), "{}", denied.body_text());
    in_session(&|| {
        assert!(crate::user::screen_history().unwrap().is_empty());
        assert_eq!(crate::user::session::take_saved_for_page().messages, ["Saved"]);
    });

    let opened = |query: &[(&str, &str)]| {
        let page = get(&ann, query).body_text();
        // the first list of the page
        let page = page[..page.find("ItemsTwo_views").unwrap()].to_string();
        let shown = ["list", "board", "tree"]
            .into_iter()
            .find(|view| page.contains(&format!("shown=\"{view}\"")))
            .unwrap_or_else(|| panic!("{page}"));
        (
            shown,
            page.matches("v-slot:card_").count(),
            page.matches("v-slot:tree_").count(),
            page.contains("chosen="),
        )
    };
    assert_eq!(opened(&[("write", "B")]), ("list", 0, 0, false));
    assert!(written("RowsSpecB"));
    assert_eq!(opened(&[("view", "board")]), ("board", 2, 0, true));
    prefer("tree");
    assert_eq!(opened(&[]), ("tree", 0, 2, false));
    // looked at for changes, the page is at the view it was written at, though the user prefers another by now
    let mut check = request("GET", "/Items.qvt");
    check.session_cookie = Some(ann.clone());
    check.set_header("X-Moqui-Watch-Check", "Other=list&Items=board");
    let page = serve_at(&world.factory, check, &root).body_text();
    let page = &page[..page.find("ItemsTwo_views").unwrap()];
    assert!(page.contains("shown=\"board\"") && !page.contains("chosen="), "{page}");
    // a view parameter of the screen's own, and a choice of a view the list has no more
    assert_eq!(opened(&[("view", "all")]), ("tree", 0, 2, false));
    // the list's own parameter before the one the lists of a page share
    assert_eq!(
        opened(&[("view", "board"), ("Items_view", "list")]),
        ("list", 0, 0, true)
    );
    // a view there is none of asks for no rows: the page, and no error that has its text
    let page = get(&ann, &[("moquiListRows", "Items.<b>"), ("write", "C")]);
    assert!(
        page.status == 200 && page.body_text().contains("shown=\"tree\""),
        "{}",
        page.body_text()
    );
    assert!(written("RowsSpecC"));
    prefer("calendar");
    assert_eq!(opened(&[]), ("list", 0, 0, false));
    let _ = std::fs::remove_dir_all(&dir);
}
