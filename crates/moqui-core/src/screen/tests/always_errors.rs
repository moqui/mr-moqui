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
        // the box of a page is for a person, without the code
        assert!(body.contains("the record is not available"), "{mode}: {body}");
        assert_eq!(body.contains("RECORD_UNAVAILABLE"), mode == "csv", "{mode}: {body}");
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

/// A refusal of the path's always-actions stands against the actions after it: an `ignore-error` call (skipped by the
/// error, it took back the error it found), a bare `clearErrors()`, or a child screen's always-actions that clear it
/// (Marble's `EditRepositories` asked for by itself, NEW-1). The render writes the refusal and runs none of the screen's
/// actions; a transition runs neither its service-call nor its actions. Allowed, all of them run.
#[test]
fn a_guards_refusal_stands_against_actions_that_clear_errors() {
    let world = super::World::open("");
    let context = world.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let dir = fixture("cleared");
    let row = |original: &str| {
        format!(
            "<service-call name=\"create#moqui.basic.LocalizedMessage\" ignore-error=\"true\" \
             in-map=\"{{original: '{original}' + (allowed ?? ''), locale: 'default', localized: 'x'}}\"/>"
        )
    };
    let guard = "<always-actions><if condition=\"allowed != 'Y'\">\
                 <return error=\"true\" message=\"RECORD_UNAVAILABLE: cleared\"/></if></always-actions>";
    let widgets = "<widgets><label text=\"${secretTitle}\"/></widgets>";
    for (file, actions) in [
        ("IgnoreError", row("SECRET-IGNORED")),
        ("ClearErrors", "<script>ec.message.clearErrors()</script>".to_string()),
    ] {
        std::fs::write(
            dir.join(format!("Root/{file}.xml")),
            format!(
                "<screen require-authentication=\"false\">{guard}\
                 <transition name=\"write\"><actions>{}{}\
                 <entity-make-value entity-name=\"moqui.basic.LocalizedMessage\" value-field=\"made\" \
                 map=\"{{original: 'SECRET-{file}-TX' + (allowed ?? ''), locale: 'default', localized: 'x'}}\"/>\
                 <entity-create value-field=\"made\"/></actions><default-response type=\"none\"/></transition>\
                 <actions>{actions}<set field=\"secretTitle\" value=\"SECRET-TITLE\"/></actions>{widgets}</screen>",
                row(&format!("SECRET-{file}-IGN")),
                if file == "ClearErrors" {
                    "<script>ec.message.clearErrors()</script>"
                } else {
                    ""
                },
            ),
        )
        .unwrap();
    }
    std::fs::write(
        dir.join("Root/Area/Clears.xml"),
        format!(
            "<screen require-authentication=\"false\"><always-actions><script>ec.message.clearErrors()</script></always-actions>\
             <actions><set field=\"secretTitle\" value=\"SECRET-TITLE\"/></actions>{widgets}</screen>"
        ),
    )
    .unwrap();
    let exists = |original: &str| {
        world
            .facade
            .find("moqui.basic.LocalizedMessage")
            .unwrap()
            .eq("original", Value::string(original))
            .one()
            .unwrap()
            .is_some()
    };
    // the context entered here keeps the messages of the requests made in it: each request starts with none
    let clear = || crate::context::ExecutionContext::with_current(|ec| ec.message().clear());
    for path in ["/IgnoreError", "/ClearErrors", "/Area/Clears"] {
        let refused = get(&world.factory, &dir, path, Some("html"), &[("lastStandalone", "true")]);
        clear();
        let body = refused.body_text();
        assert!(body.contains("m-screen-errors"), "{path}: {body}");
        assert!(!body.contains("SECRET"), "{path}: {body}");
        let allowed = get(
            &world.factory,
            &dir,
            path,
            Some("html"),
            &[("allowed", "Y"), ("lastStandalone", "true")],
        );
        clear();
        assert!(
            allowed.body_text().contains("SECRET-TITLE"),
            "{path}: {}",
            allowed.body_text()
        );
    }
    for file in ["IgnoreError", "ClearErrors"] {
        let post = |allowed: Option<&str>| {
            let mut parameters = BTreeMap::new();
            if let Some(allowed) = allowed {
                parameters.insert("allowed".to_string(), Value::string(allowed));
            }
            let out = make_render(&world.factory)
                .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
                .screen_path(format!("/{file}/write"))
                .method("POST")
                .parameters(parameters)
                .render()
                .unwrap();
            clear();
            out
        };
        let refused = post(None);
        assert_eq!(refused.status, 400, "{file}: {}", refused.body_text());
        assert!(
            refused.body_text().contains("RECORD_UNAVAILABLE"),
            "{file}: {}",
            refused.body_text()
        );
        assert!(
            !exists(&format!("SECRET-{file}-TX")),
            "{file}: the refused transition wrote"
        );
        let allowed = post(Some("Y"));
        assert_eq!(allowed.status, 200, "{file}: {}", allowed.body_text());
        assert!(
            exists(&format!("SECRET-{file}-TXY")),
            "{file}: the allowed transition did not write"
        );
        assert!(
            exists(&format!("SECRET-{file}-IGNY")),
            "{file}: the allowed call did not write"
        );
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An `ignore-error` call takes back only the errors of its own call: its own failure (a duplicate row) is gone, but an
/// error that stood before it, which kept it from running, still stands and refuses the transition (Big-Reviews1 A2-1).
#[test]
fn an_ignore_error_call_takes_back_only_its_own_errors() {
    let world = super::World::open("");
    let context = world.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let dir = fixture("ignored");
    let call = "<service-call name=\"create#moqui.basic.LocalizedMessage\" ignore-error=\"true\" \
                transaction=\"force-new\" in-map=\"{original: 'IGNORED-ROW', locale: 'default', localized: 'x'}\"/>";
    std::fs::write(
        dir.join("Root/Ignored.xml"),
        format!(
            "<screen require-authentication=\"false\">\
             <transition name=\"own\"><actions>{call}{call}</actions><default-response type=\"none\"/></transition>\
             <transition name=\"earlier\"><actions><message error=\"true\">EARLIER-ERROR</message>{call}</actions>\
             <default-response type=\"none\"/></transition>\
             <widgets><label text=\"ignored\"/></widgets></screen>"
        ),
    )
    .unwrap();
    let post = |transition: &str| {
        let out = make_render(&world.factory)
            .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
            .screen_path(format!("/Ignored/{transition}"))
            .method("POST")
            .render()
            .unwrap();
        crate::context::ExecutionContext::with_current(|ec| ec.message().clear());
        out
    };
    let own = post("own");
    assert_eq!(own.status, 200, "{}", own.body_text());
    let earlier = post("earlier");
    assert_eq!(earlier.status, 400, "{}", earlier.body_text());
    assert!(earlier.body_text().contains("EARLIER-ERROR"), "{}", earlier.body_text());
    let _ = std::fs::remove_dir_all(&dir);
}

/// An error held before the path (a failed Basic header of a signed-in user) does not hide a refusal the path adds
/// after a `clearErrors()`: the parent's always-actions clear the errors, the guard adds its own, and the screen's
/// actions, which clear the errors again, still do not run. The path's mark is a count of adds, not of errors held.
#[test]
fn a_refusal_added_after_a_clear_stands_when_an_error_was_held_before_the_path() {
    let world = super::World::open("");
    let context = world.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let dir = fixture("held");
    std::fs::create_dir_all(dir.join("Root/Clearing")).unwrap();
    std::fs::write(
        dir.join("Root/Clearing.xml"),
        "<screen require-authentication=\"false\"><always-actions><script>ec.message.clearErrors()</script></always-actions>\
         <widgets><subscreens-active/></widgets></screen>",
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Clearing/Guarded.xml"),
        "<screen require-authentication=\"false\"><always-actions><if condition=\"allowed != 'Y'\">\
         <return error=\"true\" message=\"RECORD_UNAVAILABLE: held\"/></if></always-actions>\
         <actions><script>ec.message.clearErrors()</script><set field=\"secretTitle\" value=\"SECRET-TITLE\"/></actions>\
         <widgets><label text=\"${secretTitle}\"/></widgets></screen>",
    )
    .unwrap();
    crate::context::ExecutionContext::with_current(|ec| ec.message().add_error("HELD-BEFORE: a failed login"));
    let refused = get(
        &world.factory,
        &dir,
        "/Clearing/Guarded",
        Some("html"),
        &[("lastStandalone", "true")],
    );
    crate::context::ExecutionContext::with_current(|ec| ec.message().clear());
    let body = refused.body_text();
    assert!(body.contains("<div>held</div>"), "{body}");
    assert!(!body.contains("SECRET"), "{body}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// An error the screen's actions leave is shown in a warning box (html, qvt; an `error` node in tui). When each error is
/// a report error (`ec.message.addReportError`: a find field's date that does not read, `FindDates.reportInvalid`), the
/// box stands above the widgets, which still render, so the user corrects the field in place. Any other error replaces
/// them, a plain validation error too: after one a script's own `hasError()` check (or a service-call's) leaves the rest
/// of the actions out, a guard among them, uncounted. A guard's refusal still renders nothing of the screen
/// (Big-Reviews1 4.7, Framework A2-2).
#[test]
fn a_report_error_keeps_the_widgets_and_any_other_replaces_them() {
    let context = ExecutionContextFactory::test_context();
    let factory = context.factory();
    let dir = fixture("validation");
    let screen = |actions: &str| {
        format!(
            "<screen require-authentication=\"false\"><actions>{actions}</actions>\
             <widgets><form-single name=\"FindForm\"><field name=\"thruDate\"><default-field>\
             <text-line/></default-field></field></form-single><label text=\"WIDGETS-SHOWN\"/></widgets></screen>"
        )
    };
    std::fs::write(
        dir.join("Root/Invalid.xml"),
        screen("<script>ec.message.addReportError(\"Thru: '&lt;b&gt;2026-13-01' is not a valid date\", 'thruDate')</script>"),
    )
    .unwrap();
    // a plain validation error, then a guard the script's own check leaves out: no skip is counted
    std::fs::write(
        dir.join("Root/Plain.xml"),
        screen(
            "<script>ec.message.addValidationError(null, 'thruDate', null, 'PLAIN: not a valid date'); \
             if (ec.message.hasError()) return; ec.message.addMessage('the guard ran')</script>",
        ),
    )
    .unwrap();
    std::fs::write(
        dir.join("Root/Faulty.xml"),
        screen("<message error=\"true\">FAULT: the lookup failed</message>"),
    )
    .unwrap();
    let standalone = [("lastStandalone", "true")];
    for mode in ["html", "qvt"] {
        let box_open = if mode == "html" {
            "<div class=\"alert m-screen-errors\" data-type=\"warning\""
        } else {
            "<m-container-box type=\"warning\" class=\"m-screen-errors\""
        };
        let body = get(factory, &dir, "/Invalid", Some(mode), &standalone).body_text();
        assert!(body.contains(box_open), "{mode}: {body}");
        assert!(body.contains("is not a valid date"), "{mode}: {body}");
        assert!(!body.contains("<b>2026"), "{mode}: the error text is encoded: {body}");
        assert!(
            body.contains("WIDGETS-SHOWN") && body.contains("thruDate"),
            "{mode}: {body}"
        );
        assert!(body.find(box_open) < body.find("WIDGETS-SHOWN"), "{mode}: {body}");
        let body = get(factory, &dir, "/Faulty", Some(mode), &standalone).body_text();
        assert!(
            body.contains(box_open) && body.contains("FAULT: the lookup failed"),
            "{mode}: {body}"
        );
        assert!(!body.contains("WIDGETS-SHOWN"), "{mode}: {body}");
        let body = get(factory, &dir, "/Plain", Some(mode), &standalone).body_text();
        assert!(
            body.contains(box_open) && body.contains("PLAIN: not a valid date"),
            "{mode}: {body}"
        );
        assert!(!body.contains("WIDGETS-SHOWN"), "{mode}: {body}");
        // in words: the code of a refusal is for programs, such as an agent that renders the page
        let body = get(factory, &dir, "/Guarded", Some(mode), &standalone).body_text();
        assert!(
            body.contains("<div>the record is not available</div>"),
            "{mode}: {body}"
        );
        assert!(!body.contains("SECRET"), "{mode}: {body}");
        let agent = crate::screen::RenderOrigin::Agent {
            agent_id: "assist".to_string(),
            run_id: None,
        };
        let for_agent = make_render(factory)
            .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
            .screen_path("/Guarded")
            .render_mode(mode)
            .origin(agent)
            .render()
            .unwrap()
            .body_text();
        assert!(
            for_agent.contains("RECORD_UNAVAILABLE: the record is not available"),
            "{mode}: {for_agent}"
        );
    }
    // tui: the error node first in the screen's array, then its widgets
    let body = get(factory, &dir, "/Invalid", Some("tui"), &standalone).body_text();
    let error = body.find("\"t\":\"error\"").unwrap_or_else(|| panic!("{body}"));
    assert!(body.find("WIDGETS-SHOWN").is_some_and(|at| at > error), "{body}");
    let body = get(factory, &dir, "/Faulty", Some("tui"), &standalone).body_text();
    assert!(
        body.contains("FAULT: the lookup failed") && !body.contains("WIDGETS-SHOWN"),
        "{body}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// A report error keeps the widgets only while no service call was skipped since the render started: a skipped call
/// returns no results, and when it is a guard (an access check whose answer hides a list, as SimpleScreens'
/// EditRateAmounts asks get#PayRateAccess) the widgets would show what it hides. Then the box stands alone, as for any
/// other error. A skip counts whatever sets the errors aside or clears them after it (a pushErrors block that adds a
/// validation error, a clearErrors before a new one), and a call whose own input does not validate is a skip too
/// (Big-Reviews1 4.7 reviews).
#[test]
fn a_validation_error_after_which_a_service_was_skipped_replaces_the_widgets() {
    let world = super::World::open("");
    let context = world.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let dir = fixture("skipped");
    // a guard service whose input is typed
    let services = dir.join("GuardServices.xml");
    std::fs::write(
        &services,
        "<services><service verb=\"check\" noun=\"Access\" authenticate=\"false\" transaction=\"ignore\">\
         <in-parameters><parameter name=\"amount\" type=\"BigDecimal\"/></in-parameters>\
         <out-parameters><parameter name=\"allowed\"/></out-parameters>\
         <actions><set field=\"allowed\" value=\"N\"/></actions></service></services>",
    )
    .unwrap();
    let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    let invalid = "ec.message.addReportError('Rate Amount: abc is not a number', 'rateAmount');";
    let guard = "<service-call name=\"create#moqui.basic.LocalizedMessage\" out-map=\"access\" \
                 in-map=\"{original: 'GUARD', locale: 'default', localized: 'x'}\"/>";
    // the guard called from a script, which goes on after the call as the XML actions do not
    let scripted = "ec.service.sync().name('create#moqui.basic.LocalizedMessage')\
                    .parameters({original: 'GUARD', locale: 'default', localized: 'x'}).call();";
    let screens = [
        ("SkippedGuard", format!("<script>{invalid}</script>{guard}")),
        // the trace on EditRateAmounts: a skip in a script, then a pushErrors block adds a validation error, clears, pops
        (
            "PushPop",
            format!(
                "<script>{invalid} {scripted} ec.message.pushErrors(); \
                 ec.message.addValidationError(null, 'whichPartyId', null, 'Party: not a valid id'); \
                 ec.message.clearErrors(); ec.message.popErrors()</script>"
            ),
        ),
        // a skip, a clearErrors, then a new validation error
        (
            "ClearedAfter",
            format!("<script>{invalid} {scripted} ec.message.clearErrors(); {invalid}</script>"),
        ),
        // no error before: the guard's own input does not validate (a number that is not one), so it does not run
        (
            "OwnInput",
            "<service-call name=\"check#Access\" out-map=\"access\" in-map=\"{amount: 'abc'}\"/>".to_string(),
        ),
    ];
    for (name, actions) in &screens {
        std::fs::write(
            dir.join(format!("Root/{name}.xml")),
            format!(
                "<screen require-authentication=\"false\"><actions>{actions}</actions>\
                 <widgets><label text=\"SECRET-RATES\"/></widgets></screen>"
            ),
        )
        .unwrap();
    }
    for (name, _) in &screens {
        let modes: &[&str] = if *name == "SkippedGuard" {
            &["html", "qvt", "tui"]
        } else {
            &["html"]
        };
        for mode in modes {
            let body = get(
                &world.factory,
                &dir,
                &format!("/{name}"),
                Some(mode),
                &[("lastStandalone", "true")],
            )
            .body_text();
            crate::context::ExecutionContext::with_current(|ec| ec.message().clear());
            assert!(
                body.contains("m-screen-errors") || *mode != "html",
                "{name} {mode}: {body}"
            );
            assert!(!body.contains("SECRET-RATES"), "{name} {mode}: {body}");
            assert!(!body.contains("no service named"), "{name} {mode}: {body}");
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// An optional call that fails takes back its errors and the calls skipped under it (Big-Reviews1 4.6 with 4.7): its own
/// input does not validate, so it does not run, yet a report error after it keeps the widgets below its box, and the
/// actions after the call ran with its failure in its failure-field.
#[test]
fn a_failed_optional_call_leaves_no_skip_and_a_report_error_keeps_the_widgets() {
    let world = super::World::open("");
    let context = world.factory.new_context();
    let _entered = context.enter();
    let _authz = context.disable_authz();
    let dir = fixture("optional");
    let services = dir.join("GuardServices.xml");
    std::fs::write(
        &services,
        "<services><service verb=\"check\" noun=\"Access\" authenticate=\"false\" transaction=\"ignore\">\
         <in-parameters><parameter name=\"amount\" type=\"BigDecimal\"/></in-parameters>\
         <out-parameters><parameter name=\"allowed\"/></out-parameters>\
         <actions><set field=\"allowed\" value=\"N\"/></actions></service></services>",
    )
    .unwrap();
    let failures = crate::service::lint(std::slice::from_ref(&services)).unwrap();
    assert!(failures.is_empty(), "{failures:?}");
    std::fs::write(
        dir.join("Root/Optional.xml"),
        "<screen require-authentication=\"false\"><actions>\
         <service-call name=\"check#Access\" optional=\"true\" failure-field=\"failure\" out-map=\"access\" \
         in-map=\"{amount: 'abc'}\"/>\
         <set field=\"failureKind\" from=\"failure.kind\"/>\
         <script>ec.message.addReportError('Thru: abc is not a valid date', 'thruDate')</script>\
         </actions><widgets><label text=\"WIDGETS-${failureKind}\"/></widgets></screen>",
    )
    .unwrap();
    let body = get(
        &world.factory,
        &dir,
        "/Optional",
        Some("html"),
        &[("lastStandalone", "true")],
    )
    .body_text();
    crate::context::ExecutionContext::with_current(|ec| ec.message().clear());
    assert!(
        body.contains("m-screen-errors") && body.contains("is not a valid date"),
        "{body}"
    );
    assert!(body.contains("WIDGETS-refusal"), "{body}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The errors are the request's: the box is written once, above the widgets of the first section that keeps them, and
/// the sections, includes and section-iterate entries below render without another. In csv the errors are written alone,
/// with no rows after them.
#[test]
fn the_errors_box_is_written_once_for_nested_sections_and_includes() {
    let context = ExecutionContextFactory::test_context();
    let factory = context.factory();
    let dir = fixture("once");
    std::fs::write(
        dir.join("Root/Parts.xml"),
        "<screen require-authentication=\"false\"><widgets><section name=\"Shared\">\
         <actions><set field=\"sharedText\" value=\"SHARED-PART\"/></actions>\
         <widgets><label text=\"${sharedText}\"/></widgets></section></widgets></screen>",
    )
    .unwrap();
    let parts = dir.join("Root/Parts.xml").to_string_lossy().into_owned();
    std::fs::write(
        dir.join("Root/Nested.xml"),
        format!(
            "<screen require-authentication=\"false\"><actions>\
             <script>ec.message.addReportError('ONCE: not a valid date', 'thruDate')</script>\
             <set field=\"rowList\" from=\"['R1', 'R2']\"/></actions>\
             <widgets><label text=\"OUTER-WIDGETS\"/>\
             <section name=\"Inner\"><actions><set field=\"innerText\" value=\"INNER-WIDGETS\"/></actions>\
             <widgets><label text=\"${{innerText}}\"/></widgets></section>\
             <section-iterate name=\"Each\" list=\"rowList\" entry=\"row\"><widgets><label text=\"ENTRY-${{row}}\"/></widgets>\
             </section-iterate>\
             <section-include name=\"Shared\" location=\"{parts}\"/>\
             <form-list name=\"Rows\" list=\"rowList\"><field name=\"rowId\"><default-field><display text=\"ROW\"/>\
             </default-field></field></form-list></widgets></screen>"
        ),
    )
    .unwrap();
    // a nested section that clears the errors and adds its own: its error is shown, in place of its widgets
    std::fs::write(
        dir.join("Root/Recleared.xml"),
        "<screen require-authentication=\"false\"><actions>\
         <script>ec.message.addReportError('FIRST: not a valid date', 'thruDate')</script></actions>\
         <widgets><label text=\"OUTER-WIDGETS\"/>\
         <section name=\"Refusing\"><actions><script>ec.message.clearErrors()</script>\
         <message error=\"true\">SECOND: the record is not available</message></actions>\
         <widgets><label text=\"SECRET-INNER\"/></widgets></section></widgets></screen>",
    )
    .unwrap();
    let standalone = [("lastStandalone", "true")];
    for mode in ["html", "qvt", "tui"] {
        let body = get(factory, &dir, "/Nested", Some(mode), &standalone).body_text();
        // in tui one error node; the envelope's messages name the validation error too
        let written = if mode == "tui" {
            body.matches(r#"{"t":"error","text":"ONCE: not a valid date"}"#).count()
        } else {
            body.matches("ONCE: not a valid date").count()
        };
        assert_eq!(written, 1, "{mode}: {body}");
        for shown in ["OUTER-WIDGETS", "INNER-WIDGETS", "ENTRY-R2", "SHARED-PART"] {
            assert!(body.contains(shown), "{mode} {shown}: {body}");
        }
    }
    let body = get(factory, &dir, "/Recleared", Some("html"), &standalone).body_text();
    assert!(
        body.contains("FIRST: not a valid date") && body.contains("OUTER-WIDGETS"),
        "{body}"
    );
    assert!(body.contains("SECOND: the record is not available"), "{body}");
    assert!(!body.contains("SECRET-INNER"), "{body}");
    let csv = get(factory, &dir, "/Nested", Some("csv"), &standalone).body_text();
    assert!(csv.contains("ONCE: not a valid date") && !csv.contains("ROW"), "{csv}");
    let _ = std::fs::remove_dir_all(&dir);
}
