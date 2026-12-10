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

//! An error the always-actions of a screen on the path leave (a record-scope guard's `<return error="true">`) refuses the
//! request: the render, the implicit `actions` transition's package and form rows, and the other read endpoints answer
//! the errors and none of the screen's data (plans/archive/MR-Upgrade-Framework.md, Always-actions errors).

use std::collections::BTreeMap;

use moqui_lib::object::Value;

use crate::context::ExecutionContextFactory;
use crate::screen::{make_render, RenderOutput};

/// A root and `Guarded`, whose always-actions refuse unless `allowed`, with a form-list of rows and a label; the
/// server-static `GuardedStatic` the same.
fn fixture(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-always-errors-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    std::fs::write(
        dir.join("Root.xml"),
        "<screen require-authentication=\"false\"><widgets><subscreens-active/></widgets></screen>",
    )
    .unwrap();
    for (file, extra) in [("Guarded", ""), ("GuardedStatic", " server-static=\"qvt\"")] {
        std::fs::write(
            dir.join(format!("Root/{file}.xml")),
            format!(
                "<screen require-authentication=\"false\"{extra}>\
                 <transition name=\"save\"><default-response type=\"none\"/></transition>\
                 <always-actions><if condition=\"allowed != 'Y'\">\
                 <return error=\"true\" message=\"RECORD_UNAVAILABLE: the record is not available\"/></if></always-actions>\
                 <actions><set field=\"secretTitle\" value=\"SECRET-TITLE\"/>\
                 <set field=\"rowList\" from=\"[{{rowId: 'SECRET-ROW-1'}}, {{rowId: 'SECRET-ROW-2'}}]\"/></actions>\
                 <widgets><label text=\"${{secretTitle}}\"/>\
                 <tree name=\"Nodes\"><tree-node name=\"Node\"><label text=\"${{nodeList_entry}}\" id=\"${{nodeList_entry}}\"/></tree-node>\
                 <tree-sub-node node-name=\"Node\" list=\"nodes\"><actions><script>nodes = ['SECRET-NODE']</script></actions>\
                 </tree-sub-node></tree>\
                 <form-list name=\"RowForm\" list=\"rowList\" transition=\"save\">\
                 <field name=\"rowId\"><default-field><display/></default-field></field></form-list></widgets></screen>"
            ),
        )
        .unwrap();
    }
    // an ancestor's always-actions guard refuses its subscreens' requests; a pre-actions error refuses its screen's
    std::fs::write(
        dir.join("Root/Area.xml"),
        "<screen require-authentication=\"false\"><always-actions><if condition=\"allowed != 'Y'\">\
         <return error=\"true\" message=\"RECORD_UNAVAILABLE: area\"/></if></always-actions>\
         <widgets><subscreens-active/></widgets></screen>",
    )
    .unwrap();
    std::fs::create_dir_all(dir.join("Root/Area")).unwrap();
    for (file, pre) in [("Rows", ""), ("PreErr", "<pre-actions><if condition=\"allowed != 'Y'\"><return error=\"true\" message=\"RECORD_UNAVAILABLE: pre\"/></if></pre-actions>")] {
        let target = if pre.is_empty() { dir.join("Root/Area/Rows.xml") } else { dir.join(format!("Root/{file}.xml")) };
        std::fs::write(
            target,
            format!(
                "<screen require-authentication=\"false\">{pre}<transition name=\"save\"><default-response type=\"none\"/></transition>\
                 <actions><set field=\"rowList\" from=\"[{{rowId: 'SECRET-ROW-1'}}]\"/></actions>\
                 <widgets><form-list name=\"RowForm\" list=\"rowList\" transition=\"save\">\
                 <field name=\"rowId\"><default-field><display/></default-field></field></form-list></widgets></screen>"
            ),
        )
        .unwrap();
    }
    // the screen's own actions refuse after reading its rows: the render shows the error, and so does its actions request
    std::fs::write(
        dir.join("Root/OwnError.xml"),
        "<screen require-authentication=\"false\"><transition name=\"save\"><default-response type=\"none\"/></transition>\
         <actions><set field=\"rowList\" from=\"[{rowId: 'SECRET-ROW-1'}]\"/>\
         <if condition=\"allowed != 'Y'\"><return error=\"true\" message=\"RECORD_UNAVAILABLE: own\"/></if></actions>\
         <widgets><form-list name=\"RowForm\" list=\"rowList\" transition=\"save\">\
         <field name=\"rowId\"><default-field><display/></default-field></field></form-list>\
         <tree name=\"Nodes\"><tree-node name=\"Node\"><label text=\"${nodeList_entry}\" id=\"${nodeList_entry}\"/></tree-node>\
         <tree-sub-node node-name=\"Node\" list=\"nodes\"><actions><script>nodes = ['SECRET-NODE']</script></actions>\
         </tree-sub-node></tree></widgets></screen>",
    )
    .unwrap();
    dir
}

fn get(
    factory: &std::sync::Arc<crate::context::ExecutionContextFactory>,
    dir: &std::path::Path,
    path: &str,
    mode: Option<&str>,
    parameters: &[(&str, &str)],
) -> RenderOutput {
    let mut render = make_render(factory)
        .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
        .screen_path(path)
        .parameters(
            parameters
                .iter()
                .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
                .collect::<BTreeMap<_, _>>(),
        );
    if let Some(mode) = mode {
        render = render.render_mode(mode);
    }
    render.render().unwrap_or_else(|err| panic!("{path}: {err}"))
}

/// The implicit `actions` transition answers the errors of the path's always-actions (the screen's or an ancestor's),
/// its pre-actions or the screen's own actions, with their status, and none of the screen's data: the form-list rows of
/// a screen that is not server-static (the list views' fetch), a tree's nodes, a server-static screen's rows and its
/// package; a request they allow answers as before.
#[test]
fn an_always_actions_error_refuses_the_actions_requests() {
    let context = ExecutionContextFactory::test_context();
    let factory = context.factory();
    let dir = fixture("actions");
    for path in [
        "/Guarded/actions/RowForm",
        "/Guarded/actions/Nodes",
        "/GuardedStatic/actions/RowForm",
        "/GuardedStatic/actions",
        "/OwnError/actions/RowForm",
        "/OwnError/actions/Nodes",
        "/Area/Rows/actions/RowForm",
        "/PreErr/actions/RowForm",
    ] {
        let refused = get(factory, &dir, path, None, &[("treeNodeId", "#")]);
        let body = refused.body_text();
        assert_eq!(refused.status, 400, "{path}: {body}");
        assert!(body.contains("RECORD_UNAVAILABLE"), "{path}: {body}");
        assert!(!body.contains("SECRET"), "{path}: {body}");
        let allowed = get(factory, &dir, path, None, &[("allowed", "Y"), ("treeNodeId", "#")]);
        assert_eq!(allowed.status, 200, "{path}: {}", allowed.body_text());
        assert!(
            allowed.body_text().contains("SECRET"),
            "{path}: {}",
            allowed.body_text()
        );
    }
    // the scan resolver of a refused screen answers the error, not a lookup
    let scan = get(factory, &dir, "/Guarded/scanResolve", None, &[("scan", "SECRET-ROW-1")]);
    assert_eq!(scan.status, 400, "{}", scan.body_text());
    assert!(scan.body_text().contains("RECORD_UNAVAILABLE"), "{}", scan.body_text());
    let _ = std::fs::remove_dir_all(&dir);
}

/// The render, the rule the endpoints follow, writes the errors in place of the widgets after an always-actions error
/// (html, and a csv export of the list), and an xlsx export makes no workbook; allowed, it writes the rows.
#[test]
fn an_always_actions_error_stops_the_render_in_every_mode() {
    let context = ExecutionContextFactory::test_context();
    let factory = context.factory();
    let dir = fixture("render");
    for mode in ["html", "csv"] {
        let refused = get(factory, &dir, "/Guarded", Some(mode), &[]);
        let body = refused.body_text();
        assert!(!body.contains("SECRET"), "{mode}: {body}");
        assert!(body.contains("RECORD_UNAVAILABLE"), "{mode}: {body}");
        // the qvt render of a path is its root's shell unless the last screen renders alone
        let allowed = get(
            factory,
            &dir,
            "/Guarded",
            Some(mode),
            &[("allowed", "Y"), ("lastStandalone", "true")],
        );
        assert!(
            allowed.body_text().contains("SECRET-ROW-1"),
            "{mode}: {}",
            allowed.body_text()
        );
    }
    // an xlsx export writes no sheet of the list: no workbook at all
    let xlsx = make_render(factory)
        .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
        .screen_path("/Guarded")
        .render_mode("xlsx")
        .render();
    assert!(xlsx.is_err(), "a workbook of a refused screen");
    let _ = std::fs::remove_dir_all(&dir);
}

/// A form-list with a find of its own reads no list of the screen's actions, but its actions request runs them as the
/// render does, so their guard refuses the rows too.
#[test]
fn a_screen_actions_guard_refuses_the_rows_of_a_list_with_its_own_find() {
    let world = super::World::open("");
    let mut row = world.facade.make_value("moqui.basic.LocalizedMessage").unwrap();
    row.set("original", Value::string("SECRET-ROW-E"));
    row.set("locale", Value::string("default"));
    row.set("localized", Value::string("secret"));
    row.create(&world.facade).unwrap();
    let context = world.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let dir = fixture("find");
    std::fs::write(
        dir.join("Root/FindGuarded.xml"),
        "<screen require-authentication=\"false\"><transition name=\"save\"><default-response type=\"none\"/></transition>\
         <actions><if condition=\"allowed != 'Y'\"><return error=\"true\" message=\"RECORD_UNAVAILABLE: find\"/></if></actions>\
         <widgets><form-list name=\"Messages\" list=\"messageList\" transition=\"save\">\
         <entity-find entity-name=\"moqui.basic.LocalizedMessage\" list=\"messageList\"/>\
         <field name=\"original\"><default-field><display/></default-field></field></form-list></widgets></screen>",
    )
    .unwrap();
    // allowed first: the context entered here keeps the messages of the requests made in it
    let allowed = get(
        &world.factory,
        &dir,
        "/FindGuarded/actions/Messages",
        None,
        &[("allowed", "Y")],
    );
    assert!(allowed.body_text().contains("SECRET-ROW-E"), "{}", allowed.body_text());
    let refused = get(&world.factory, &dir, "/FindGuarded/actions/Messages", None, &[]);
    assert_eq!(refused.status, 400, "{}", refused.body_text());
    assert!(!refused.body_text().contains("SECRET"), "{}", refused.body_text());
    let _ = std::fs::remove_dir_all(&dir);
}
