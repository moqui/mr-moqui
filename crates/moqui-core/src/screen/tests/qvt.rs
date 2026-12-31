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

//! The qvt mode: the Vue template each element writes. A fixture screen in `script/testdata/screen/qvt/render/<name>.xml`
//! is rendered and compared with `<name>.qvt` beside it. Set `UPDATE_GOLDEN=1` to rewrite the expected files, then
//! read the diff. Every template, here and in the other tests that render one, is compiled with the vendored
//! Vue compiler in QuickJS and fails on any compiler error.

use std::collections::BTreeMap;
use std::path::PathBuf;

use crate::context::ExecutionContextFactory;
use crate::screen::{make_render, vue_check};
use moqui_lib::object::Value;

fn render_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/script/testdata/screen/qvt/render")
}

fn compiler_script() -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/webroot/screen/webroot/libs/vue/compiler-dom.cjs.js");
    std::fs::read_to_string(&path).unwrap_or_else(|err| panic!("{}: {err}; run ./moq build-js", path.display()))
}

/// Assert that every template compiles with the Vue compiler.
pub(crate) fn assert_compiles(names: &[String], templates: &[String]) {
    assert_eq!(names.len(), templates.len());
    let errors = vue_check::compile_errors(&compiler_script(), templates).unwrap();
    let named: Vec<String> = errors
        .iter()
        .map(|error| {
            let index: usize = error.split(':').next().and_then(|text| text.parse().ok()).unwrap_or(0);
            format!("{}: {error}", names.get(index).map_or("?", String::as_str))
        })
        .collect();
    assert!(named.is_empty(), "Vue compiler errors:\n{}", named.join("\n"));
}

fn render_path(name: &str, path: &str, parameters: &[(&str, &str)]) -> String {
    let context = ExecutionContextFactory::test_context();
    let map: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
        .collect();
    let output = make_render(context.factory())
        .root_screen(render_dir().join(format!("{name}.xml")).to_string_lossy().into_owned())
        .screen_path(path)
        .render_mode("qvt")
        .parameters(map)
        .render()
        .unwrap_or_else(|err| panic!("{name}: {err}"));
    assert_eq!(output.content_type(), Some("text/html;charset=UTF-8"));
    output.body_text()
}

fn check(name: &str, parameters: &[(&str, &str)]) -> String {
    check_path(name, "", name, parameters)
}

fn check_path(name: &str, screen_path: &str, golden: &str, parameters: &[(&str, &str)]) -> String {
    let actual = render_path(name, screen_path, parameters);
    let path = render_dir().join(format!("{golden}.qvt"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &actual).unwrap();
    } else {
        let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing {}", path.display()));
        assert_eq!(actual, expected, "{name} differs from {}", path.display());
    }
    assert_compiles(&[golden.to_string()], std::slice::from_ref(&actual));
    actual
}

#[test]
fn containers_links_and_labels() {
    let out = check("containers", &[]);
    // data is text and not an interpolation
    assert!(!out.contains("{{"), "{out}");
    // a button-menu is named by its text, not Quasar's "Expand"; its rows are plain rows around their controls, so each
    // action is one entry (a clickable row was a second button of the same name), and its menu has the keyboard of
    // m-button-menu (ACC-UI-041)
    assert!(
        out.contains(
            r#"<q-btn-dropdown dense unelevated no-caps toggle-aria-label="Actions" content-class="m-button-menu""#
        ),
        "{out}"
    );
    assert!(
        out.contains(r#"<q-item class="m-button-menu-item"><q-item-section>"#),
        "{out}"
    );
    assert!(!out.contains("<q-item clickable"), "{out}");
    // a container-dialog's tooltip, expanded; a hidden-form-link is a flat button with its text at the left, and its
    // background-* attributes are the m-form's submit-* properties, as a form-single's
    for expected in [
        r#"<m-container-dialog id="TipDlg" color="primary" button-text="" button-icon="sym_o_add" title="" tooltip="Add for Ada">"#,
        r#"<m-form action="/save" class="m-link-form" read-only submit-stay submit-message="Saved Ada" submit-reload-id="Dyn" submit-hide-id="Dlg"><q-btn dense no-caps type="submit" flat class="m-link m-link-left text-primary">Mark done</q-btn></m-form>"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
}

#[test]
fn form_single_with_every_field_type() {
    let out = check("fields", &[("_openDialog", "none")]);
    assert!(out.contains("v-slot:default=\"formProps\""), "{out}");
    assert!(out.contains(":fields-initial=\""), "{out}");
    for initial in [
        "'flag':[]",
        "'flagOn':['Y']",
        "'flags':['A','B']",
        "'allFlags':['A','B']",
        // a time-range's two texts, its default from and the default through
        "'windowFrom':'now-24h'",
        "'thru':'now'",
    ] {
        assert!(out.contains(initial), "{initial} in {out}");
    }
    assert!(
        out.contains(r#"<m-time-range name="window" id="Everything_window" from-name="windowFrom" thru-name="thru""#),
        "{out}"
    );
    assert!(
        out.contains(r#"<div class="q-my-md"><m-form name="Everything""#),
        "{out}"
    );
    assert!(
        out.contains(r#"<div class="q-ma-sm invoice-field"><m-text-line id="Everything_firstName""#),
        "{out}"
    );
    assert!(
        // an ai-opt-out field's box is marked for the Assist client (design-people PE-21)
        out.contains(
            r#"<div class="q-ma-sm invoice-idle" data-ai-opt-out="field" data-ai-field="bio"><m-text-area name="bio""#
        ),
        "{out}"
    );
    assert!(
        out.contains(
            r#"<div class="q-my-sm big-row"><div class="big-row-item">Big</div><div class="big-row-item"><m-radio"#
        ),
        "{out}"
    );
    for wrapper in [
        "m-text-line",
        "m-text-area",
        "m-drop-down",
        "m-check",
        "m-radio",
        "m-date-time",
        "m-date-period",
        "m-display",
        "m-file",
        "m-text-find",
        "m-range-find",
    ] {
        assert!(out.contains(&format!("<{wrapper}")), "{wrapper} in {out}");
    }
    for raw in ["<q-input", "<q-select", "<q-date", "<q-time", "<q-field"] {
        assert!(!out.contains(raw), "{raw} in {out}");
    }
    // a dynamic-options transition declared method="get" answers no POST, so the drop-down is told to ask with GET; the
    // ac-transition of method any is asked as before
    assert_eq!(out.matches(r#"options-method="get""#).count(), 1, "{out}");
    assert!(out.contains(r#"options-url="/options" options-method="get""#), "{out}");
}

/// `context` is an m-screen-context with the request's values (a title localized and encoded, an expression that comes to
/// nothing left out), and `shell-providers`, a child of the screen, renders nothing in any mode.
#[test]
fn the_screen_context_and_the_shell_providers() {
    let out = check("shell", &[]);
    assert!(
        out.contains(r#"<m-screen-context record-entity="moqui.test.Order" record-id="SO10023" title="Order {{x}} &amp; more" selection-form="ItemList"></m-screen-context>"#),
        "{out}"
    );
    assert!(
        out.contains(r#"<m-screen-context record-entity="moqui.test.Order"></m-screen-context>"#),
        "{out}"
    );
    assert!(
        out.contains(r#"<m-screen-context :state="{'unsaved':2,'order':'SO10023','none':null}"></m-screen-context>"#),
        "{out}"
    );
    for provider in ["quick-create", "QuickNote", "palette", "Records", "g l"] {
        assert!(!out.contains(provider), "{provider} in {out}");
    }
    for mode in ["html", "text", "csv", "xml"] {
        let context = ExecutionContextFactory::test_context();
        let output = make_render(context.factory())
            .root_screen(render_dir().join("shell.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode(mode)
            .render()
            .unwrap_or_else(|err| panic!("{mode}: {err}"));
        let text = output.body_text();
        // csv and xml write only forms
        assert!(
            matches!(mode, "csv" | "xml") || text.contains("the context renders nothing visible"),
            "{mode}: {text}"
        );
        for written in ["SO10023", "screen-context", "QuickNote", "Records"] {
            assert!(!text.contains(written), "{written} in {mode}: {text}");
        }
    }
}

/// `dashboard` is a grid of cells, one per child (a card whose condition is false leaves an empty cell the style sheet
/// hides), and `number-card` an m-number-card: the title localized and encoded, the value and delta expanded, a link to a
/// screen as its path with the query, a link elsewhere external, the sparkline passed on. The html mode writes plain cards,
/// the sparkline an svg path as `moqui.sparklinePath` draws it (a place empty or not a number a gap in its own position),
/// and the text mode a line.
#[test]
fn a_dashboard_lays_out_number_cards() {
    let out = check("Dashboard", &[]);
    for expected in [
        r#"<div id="Counters" class="m-dashboard q-mx-sm counters" style="--m-dashboard-min:160px">"#,
        r#"<div class="m-dashboard-item"><m-number-card title="Open orders" value="42" delta="+3" icon="sym_o_receipt_long" href="/Orders?statusId=Open"></m-number-card>"#,
        r#"<m-number-card title="Late shipments" value="3" delta="+1" delta-good="down" href="https://example.com/late" external size="lg" sparkline="3,5,x,4,,8"></m-number-card>"#,
        r#"<div class="m-dashboard-item"></div>"#,
        r#"<m-number-card id="Revenue" title="Revenue {{x}} &amp; more" value="$1,200" delta="-5%" icon="fa fa-dollar" size="sm" class="wide"></m-number-card>"#,
        r#"<div class="m-dashboard q-mx-sm"><div class="m-dashboard-item"><m-number-card title="Plain" value="7"></m-number-card>"#,
        // a ${} url is expanded and resolved against the screen on the server
        r#"<m-number-card title="Held orders" value="1" href="/Orders?statusId=Held"></m-number-card>"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert!(!out.contains("Hidden"), "{out}");
    for (mode, expected) in [
        (
            "html",
            vec![
                r#"<div id="Counters" class="dashboard counters" style="--dashboard-min:160px"><div class="dashboard-item">"#,
                r#"<a href="/Orders?statusId=Open" class="number-card"><span class="material-symbols-outlined icon" aria-hidden="true">receipt_long</span> <span class="number-card-title">Open orders</span><strong class="number-card-value">42</strong><span class="number-card-delta" data-tone="good">+3</span></a>"#,
                concat!(
                    r#"<span class="number-card-delta" data-tone="bad">+1</span><svg class="number-card-spark" viewBox="0 0 100 24" "#,
                    r#"preserveAspectRatio="none" aria-hidden="true" focusable="false"><path d="M0.00,22.00 L20.00,14.00  M60.00,18.00  "#,
                    r#"M100.00,2.00" fill="none""#,
                ),
                r#"<div id="Revenue" class="number-card wide" data-size="sm"><i class="fa fa-dollar"></i> <span class="number-card-title">Revenue {{x}} &amp; more</span>"#,
                r#"<span class="number-card-delta" data-tone="bad">-5%</span>"#,
            ],
        ),
        (
            "text",
            vec!["Open orders: 42 (+3)", "Late shipments: 3 (+1)", "Plain: 7"],
        ),
        (
            "html-print",
            vec![
                r#"<div class="number-card"><div class="number-card-title">Open orders</div><div class="number-card-value">42</div><div>+3</div></div>"#,
            ],
        ),
    ] {
        let context = ExecutionContextFactory::test_context();
        let output = make_render(context.factory())
            .root_screen(render_dir().join("Dashboard.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode(mode)
            .render()
            .unwrap_or_else(|err| panic!("{mode}: {err}"));
        let text = output.body_text();
        for expected in expected {
            assert!(text.contains(expected), "{expected} in {mode}: {text}");
        }
        assert!(!text.contains("Hidden"), "{mode}: {text}");
    }
}

/// `nav-card` is an m-nav-card: the title and the text localized and encoded, the link a number-card's (a screen's path, a
/// link elsewhere external), and its child links text links in the card's slot whatever their link-type; a card or a child
/// link whose condition is false writes nothing. `dashboard` lays the cards out. The html mode writes a plain card whose title
/// is the anchor, the text and print modes "Title: text".
#[test]
fn a_nav_card_is_one_link_with_its_text_links() {
    let out = render_path("Dashboard", "", &[]);
    for expected in [
        r#"<div id="Featured" class="m-dashboard q-mx-sm" style="--m-dashboard-min:280px"><div class="m-dashboard-item"><m-nav-card title="Orders" text="Find {{x}} &amp; open orders" icon="sym_o_receipt_long" href="/Orders" size="lg"><m-link href="/Orders?statusId=Open" class="m-link-text">Open ones</m-link>"#,
        r#"<a href="https://example.com/help" class="m-link-text">Help</a>"#,
        r#"<m-nav-card id="Late" title="Late" href="https://example.com/late" external class="wide"></m-nav-card>"#,
        r#"<m-nav-card title="Counted" text="42 open" icon="fa fa-hashtag"></m-nav-card>"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert!(!out.contains("Hidden"), "{out}");
    for (mode, expected) in [
        (
            "html",
            vec![
                r#"<div class="nav-card" data-size="lg"><span class="material-symbols-outlined icon" aria-hidden="true">receipt_long</span> <a href="/Orders" class="nav-card-title">Orders</a><span class="nav-card-text">Find {{x}} &amp; open orders</span><div class="nav-card-links"><a href="/Orders?statusId=Open">Open ones</a>"#,
                r#"<a href="https://example.com/help">Help</a>"#,
                r#"<div id="Late" class="nav-card wide"><a href="https://example.com/late" class="nav-card-title">Late</a></div>"#,
                r#"<span class="nav-card-title">Counted</span><span class="nav-card-text">42 open</span></div>"#,
            ],
        ),
        (
            "text",
            vec!["Orders: Find {{x}} & open orders", "\nLate  ", "Counted: 42 open"],
        ),
        (
            "html-print",
            vec![
                // the print document is HTML (a PDF's Chromium reads the reference as the brace)
                r#"<div class="nav-card"><span class="nav-card-title">Orders</span>: Find &#123;&#123;x}} &amp; open orders</div>"#,
                r#"<div class="nav-card"><span class="nav-card-title">Late</span></div>"#,
            ],
        ),
    ] {
        let context = ExecutionContextFactory::test_context();
        let output = make_render(context.factory())
            .root_screen(render_dir().join("Dashboard.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode(mode)
            .render()
            .unwrap_or_else(|err| panic!("{mode}: {err}"));
        let text = output.body_text();
        for expected in expected {
            assert!(text.contains(expected), "{expected} in {mode}: {text}");
        }
        assert!(!text.contains("Hidden"), "{mode}: {text}");
    }
}

/// `chatter` and `record-files` are an m-chatter and an m-record-files with the request's record and hints (an expression that
/// comes to nothing left out, a false condition nothing): the client finds the theme's subscreen of the current app root. A
/// text-area with editor-type rich or rich-light is an m-text-area with that editor type and the mention or record
/// transition's URL, which a plain text-area leaves out. The html mode writes no link without a theme value, and the text modes nothing.
#[test]
fn the_record_panels_and_the_rich_text_editors() {
    let out = check("records", &[]);
    for expected in [
        r#"<m-chatter id="TaskChatter" record-entity="moqui.test.Task" record-id="T100" default-tab="activity" hide="message"></m-chatter>"#,
        r#"<m-chatter record-entity="moqui.test.Task"></m-chatter>"#,
        r#"<m-record-files record-entity="moqui.test.Task" record-id="T100" class="q-mt-sm"></m-record-files>"#,
        r#"editor-type="rich-light""#,
        r#"mention-url="/mentions""#,
        r#"editor-type="rich" rows="6""#,
        r#"record-url="/records""#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert_eq!(out.matches("<m-chatter").count(), 2, "{out}");
    assert_eq!(out.matches("mention-url").count(), 1, "{out}");
    assert_eq!(out.matches("record-url").count(), 1, "{out}");
    for mode in ["html", "text", "csv", "xml"] {
        let context = ExecutionContextFactory::test_context();
        let output = make_render(context.factory())
            .root_screen(render_dir().join("records.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode(mode)
            .render()
            .unwrap_or_else(|err| panic!("{mode}: {err}"));
        let text = output.body_text();
        assert!(
            matches!(mode, "csv" | "xml") || text.contains("the panels render no text of their own"),
            "{mode}: {text}"
        );
        for written in ["T100", "chatter", "record-panel", "TaskChatter"] {
            assert!(!text.contains(written), "{written} in {mode}: {text}");
        }
    }
}

/// `html-view` is an m-html-view with the HTML and text as attribute values (so `{{` in a message is never compiled), the
/// allow-remote condition and the cid map bound; a false condition writes nothing. The html mode cleans the HTML on the
/// server into a frame sandboxed without scripts whose policy loads only data: images; the text modes write its text.
#[test]
fn the_html_view_element() {
    let out = check("htmlview", &[]);
    for expected in [
        r#"<m-html-view id="Body" html="&lt;p&gt;Hi {{ada}} &lt;b&gt;there&lt;/b&gt;&lt;script&gt;alert(1)&lt;/script&gt;&lt;img src=&quot;cid:logo@x&quot;&gt;&lt;/p&gt;" :allow-remote="true" :cid-map="{'logo@x':'/apps/mail/attachment?id=7'}" class="q-mt-sm"></m-html-view>"#,
        r#"<m-html-view text="Plain {{text}} &amp; more" :collapse-quotes="false" dark="off"></m-html-view>"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert_eq!(out.matches("<m-html-view").count(), 2, "{out}");
    let render = |mode: &str| {
        let context = ExecutionContextFactory::test_context();
        let output = make_render(context.factory())
            .root_screen(render_dir().join("htmlview.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode(mode)
            .render()
            .unwrap_or_else(|err| panic!("{mode}: {err}"));
        output.body_text()
    };
    let html = render("html");
    assert_eq!(html.matches("<iframe").count(), 2, "{html}");
    assert!(
        html.contains(r#"sandbox="allow-popups allow-popups-to-escape-sandbox""#),
        "{html}"
    );
    assert!(
        !html.contains("allow-scripts") && !html.contains("allow-same-origin"),
        "{html}"
    );
    assert!(html.contains("img-src data:;"), "{html}");
    assert!(
        !html.to_lowercase().contains("&lt;script"),
        "the cleaned body has no script: {html}"
    );
    assert!(html.contains("Hi {{ada}}"), "{html}");
    let text = render("text");
    assert!(text.contains("Hi {{ada}} there"), "{text}");
    assert!(text.contains("Plain {{text}} & more"), "{text}");
    assert!(!text.contains("alert(1)") || !text.contains("<script"), "{text}");
}

/// `code-view` is an m-code with the code as an attribute value (so `{{` in a file is never compiled), the file name or language
/// and the line options; a false condition writes nothing. The html and print modes write a pre of the code, escaped; the text
/// modes the code; the tui mode a pre block of an html node.
#[test]
fn the_code_view_element() {
    let out = check("codeview", &[]);
    for expected in [
        "<m-code id=\"Source\" text=\"fn main() {\n    let t = &quot;{{x}} &lt;b&gt;&quot;;\n}\n\" file-name=\"src/main.rs\" highlight-lines=\"2\" class=\"q-mt-sm\"></m-code>",
        "<m-code text=\"fn main() {\n    let t = &quot;{{x}} &lt;b&gt;&quot;;\n}\n\" language=\"rust\" :line-numbers=\"false\"></m-code>",
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert_eq!(out.matches("<m-code").count(), 2, "{out}");
    let html = render_mode("codeview", "", "html", &[]);
    assert!(
        html.contains("<pre id=\"Source\" class=\"code-view q-mt-sm\"><code>fn main() {\n    let t = &quot;{{x}} &lt;b&gt;&quot;;\n}</code></pre>"),
        "{html}"
    );
    assert_eq!(html.matches("<pre").count(), 2, "{html}");
    let text = render_mode("codeview", "", "text", &[]);
    assert!(text.contains("fn main() {\n    let t = \"{{x}} <b>\";\n}\n"), "{text}");
    let tui = render_mode("codeview", "", "tui", &[]);
    assert!(tui.contains("pre") && tui.contains("{{x}} <b>"), "{tui}");
}

/// `map-view` is an m-map with its checked configuration as a literal of a bound attribute (so `{{` in a label is never
/// compiled): WGS84, longitude first, a place off the globe left out and a zero kept, the transition of the effective
/// configuration as config-url; a false condition writes nothing. html and print write the places as text with the
/// attribution, the text modes a line a place, tui the map component with the places.
#[test]
fn the_map_view_element() {
    let out = check("mapview", &[]);
    for expected in [
        r#"<m-map id="Offices" :config="{'profileId':'OUTLINE','zoom':3,'points':[{'id':'p0','lon':-87.6298,'lat':41.8781,'label':'Chicago &lt;office&gt; {{x}}','precisionEnumId':'GPP_POSTAL_AREA','precision':'Postal-area representative point','source':'Census 2026'},{'id':'p1','lon':0,'lat':0,'label':'Null Island'}],'pick':true}" class="q-mt-sm"></m-map>"#,
        r#"'layers':['PARKS','TRAILS'],'extent':[-0.5,51.3,0.3,51.7]"#,
        r#"config-url="/mapConfig" height="240px"></m-map>"#,
        r#"'center':[10,20],'zoom':4,'projection':'EPSG:4326','adapter':'party','recordKey':{'partyId':'P1'},'points':[]"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert_eq!(out.matches("<m-map").count(), 3, "{out}");
    assert!(!out.contains("Nowhere"), "{out}");
    let html = render_mode("mapview", "", "html", &[]);
    for expected in [
        r#"<div id="Offices" class="map-view q-mt-sm"><ul class="map-view-places"><li><strong class="map-view-label">Chicago &lt;office&gt; {{x}}</strong> <span class="map-view-coordinates">41.87810, -87.62980</span> <span class="map-view-precision">Postal-area representative point</span> <span class="map-view-source">Census 2026</span></li><li><strong class="map-view-label">Null Island</strong> <span class="map-view-coordinates">0.00000, 0.00000</span></li></ul><div class="map-view-attribution">Map data: Natural Earth</div></div>"#,
        r#"<strong class="map-view-label">London &amp; Co</strong> <span class="map-view-coordinates">51.50740, -0.12780</span> <span class="map-view-precision">User-confirmed point</span> <span class="map-view-source">Entered</span>"#,
        r#"<div class="map-view-center">Center: 20.00000, 10.00000</div>"#,
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    assert_eq!(html.matches("map-view-attribution").count(), 3, "{html}");
    let print = render_mode("mapview", "", "html-print", &[]);
    assert!(
        print.contains(r#"<span class="map-view-coordinates">51.50740, -0.12780</span>"#),
        "{print}"
    );
    let text = render_mode("mapview", "", "text", &[]);
    for expected in [
        "Chicago <office> {{x}}: 41.87810, -87.62980 (Postal-area representative point; Census 2026)",
        "Null Island: 0.00000, 0.00000",
        "London & Co: 51.50740, -0.12780 (User-confirmed point; Entered)",
        "Center: 20.00000, 10.00000",
        "Map data: Natural Earth",
    ] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    let tui = render_mode("mapview", "", "tui", &[]);
    assert!(
        tui.contains(r#""name":"map""#)
            && tui.contains(r#""label":"Chicago <office> {{x}}""#)
            && tui.contains(r#""pick":true"#),
        "{tui}"
    );
}

#[test]
fn form_lists() {
    let out = check("lists", &[]);
    assert!(out.contains("<m-form-paginate"), "{out}");
    assert!(out.contains("class=\"tr\""), "{out}");
    // Both arrows retain their advertised direction even when that direction is already active.
    // Existing NULLS/direction suffixes and case wrappers follow OrderBy::parse; ASC overrides a leading minus.
    // A similarly named sort token must not mark the Qty column active.
    for (label, order, current) in [
        ("Sort ID ascending", "id", false),
        ("Sort ID descending", "-id", true),
        ("Sort Title ascending", "%5Etitle", true),
        ("Sort Title descending", "-%5Etitle", false),
        ("Sort Qty ascending", "qty", false),
        ("Sort Qty descending", "-qty", false),
        ("Sort Status ascending", "status", false),
        ("Sort Status descending", "-status", true),
    ] {
        let label_at = out.find(&format!("aria-label=\"{label}\"")).unwrap();
        let start = out[..label_at].rfind("<m-link ").unwrap();
        let end = label_at + out[label_at..].find('>').unwrap();
        let link = &out[start..end];
        assert!(link.contains(&format!("orderByField={order}\"")), "{link}");
        assert_eq!(link.contains("aria-current=\"true\""), current, "{link}");
        assert!(link.contains(&format!("title=\"{label}\"")), "{link}");
    }
    // Find Options with find fields and no header-field submit gets a Find submit of its own (Dialog), so it can be
    // applied; FindSubmit declares its own and gets no second
    let find = r#"class="m-find-submit" type="submit" label="Find""#;
    let dialog = &out[out.find(r#"id="Dialog_header""#).expect("Dialog's find form")..];
    let dialog = &dialog[..dialog.find("</m-form-link>").unwrap()];
    assert!(dialog.contains(find), "{dialog}");
    let declared = &out[out.find(r#"id="FindSubmit_header""#).expect("FindSubmit's find form")..];
    let declared = &declared[..declared.find("</m-form-link>").unwrap()];
    assert!(!declared.contains("m-find-submit"), "{declared}");
    assert_eq!(declared.matches(r#"type="submit""#).count(), 1, "{declared}");
    // a row's default-field submit is no header-field submit: the Find submit is written (DefaultSubmit)
    let row_submit = &out[out
        .find(r#"id="DefaultSubmit_header""#)
        .expect("DefaultSubmit's find form")..];
    let row_submit = &row_submit[..row_submit.find("</m-form-link>").unwrap()];
    assert!(row_submit.contains(find), "{row_submit}");
    // the spreadsheet export is an Office Open XML file, named so (PUR-UI-005)
    assert!(out.contains("<q-item-section>XLSX</q-item-section>"), "{out}");
    assert!(!out.contains(">XLS<"), "{out}");
    // an unpaginated list whose only tool is an export still has its Export menu, in the nav row before its table
    // (COM-UI-006)
    let table_at = out.find(r#"id="ExportOnly_table""#).expect("ExportOnly's table");
    let before = &out[..table_at];
    let nav = &before[before.rfind("form-list-nav-row").expect("a nav row")..];
    assert!(nav.contains(r#"label="Export""#), "{nav}");
    assert!(nav.contains("saveFilename=ExportOnly.csv"), "{nav}");
}

/// An anchor to a transition that only redirects is a link to that screen. A transition with actions, and
/// `expand-transition-url="false"`, stay on the transition so a submit still posts it.
#[test]
fn an_alias_transition_link_points_at_the_screen() {
    // `.qvt` is always-standalone, so the body is List. A plain path renders Alias and stops at its placeholder.
    let out = render_path("Alias", "/List.qvt", &[]);
    assert_compiles(&["alias".to_string()], std::slice::from_ref(&out));
    assert!(out.contains("href=\"/Detail?id=I1&amp;fromResponse=yes\""), "{out}");
    assert!(
        out.contains(
            "<m-link href=\"/Detail?id=I1&amp;fromResponse=yes\" id=\"Rows_id_0_detail\" class=\"m-link-text\">"
        ),
        "{out}"
    );
    assert!(out.contains("href=\"/List/detail?id=I1\""), "{out}");
    assert!(out.contains("href=\"/List/acted?id=I1\""), "{out}");
    // an expression url gives its id the expression's names, not its unexpanded text
    assert!(out.contains("id=\"Rows_fix_0_fixUrl\""), "{out}");
    assert!(!out.contains("${fixUrl}"), "{out}");
    // and in html, whose renderer has the same rule
    let context = ExecutionContextFactory::test_context();
    let html = make_render(context.factory())
        .root_screen(render_dir().join("Alias.xml").to_string_lossy().into_owned())
        .screen_path("/List")
        .render_mode("html")
        .render()
        .unwrap()
        .body_text();
    assert!(html.contains("id=\"Rows_fix_0_fixUrl\""), "{html}");
    // expand defaults to true, so this submit goes to the screen. false keeps the post on the transition.
    assert!(out.contains("action=\"/Detail\""), "{out}");
    assert!(out.contains("action=\"/List/detail\""), "{out}");
    // The extra path of an alias is the path-parameter, outside the row so the row's id is not the source.
    assert!(
        out.contains("href=\"/Detail?id=I1\" class=\"m-link-text\">By path"),
        "{out}"
    );
    // type=none is not a screen URL, so the anchor is <a>. The alias above stays m-link. In a list cell a screen link is text.
    // It is the browser's to follow, so the shell does not take the click (onScreenAnchorClick in WebrootVue.qvt.js).
    assert!(
        out.contains("<a href=\"/List/gone\" class=\"m-link-text\" data-browser-navigation>"),
        "{out}"
    );
    assert!(!out.contains("<m-link href=\"/List/gone\">"), "{out}");
    // An http(s) value with url-type screen is that string, not a screen walk.
    assert!(
        out.contains("<a href=\"https://example.com/x\" class=\"m-link-text\">"),
        "{out}"
    );
    // A screen that does not exist is `#`.
    assert!(out.contains(">#</span>"), "{out}");
    // The query of an alias transition's url goes to the screen it names, beside the response's parameters.
    assert!(
        out.contains("href=\"/Detail?id=Q2&amp;fromResponse=yes\" class=\"m-link-text\">With query"),
        "{out}"
    );
}

/// A render of a fixture screen in another mode, at a subscreen path.
fn render_mode(name: &str, path: &str, mode: &str, parameters: &[(&str, &str)]) -> String {
    let context = ExecutionContextFactory::test_context();
    let map: BTreeMap<String, Value> = parameters
        .iter()
        .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
        .collect();
    make_render(context.factory())
        .root_screen(render_dir().join(format!("{name}.xml")).to_string_lossy().into_owned())
        .screen_path(path)
        .render_mode(mode)
        .parameters(map)
        .render()
        .unwrap_or_else(|err| panic!("{name} {mode}: {err}"))
        .body_text()
}

/// `container-split` is an m-container-split with its attributes (the style expanded, back-text localized) and its panes as
/// the side and main slots; the selection is read from the URL in the browser. html is two columns with the selection and a
/// back link without it, and the text modes write the side and then the main pane.
#[test]
fn a_split_is_a_splitter_with_a_side_and_a_main_pane() {
    let out = check("split", &[("partyId", "P7")]);
    for expected in [
        r#"<m-container-split id="ContactSplit" side-width="300" min-main="520" select-parameter="partyId" back-text="All contacts" class="contacts-split"><template v-slot:side><p class="text-inline">the side list</p>"#,
        r#"</template><template v-slot:main><p class="text-inline">the selected P7</p>"#,
        r#"<m-container-split side-position="right" height="calc(100vh - 160px)"><template v-slot:side><span class="text-inline">right side</span>"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert_eq!(out.matches("</template></m-container-split>").count(), 2, "{out}");
    let html = render_mode("split", "", "html", &[("partyId", "P7")]);
    for expected in [
        r#"<div id="ContactSplit" class="split contacts-split" style="--split-side:300px" data-select="partyId" data-selected><div class="split-side">"#,
        r#"<div class="split-main"><a class="split-back" href="/">&larr; All contacts</a>"#,
        r#"<div class="split split-right" style="--split-side:320px"><div class="split-side">"#,
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    let unselected = render_mode("split", "", "html", &[]);
    assert!(
        !unselected.contains("data-selected") && !unselected.contains("split-back"),
        "{unselected}"
    );
    for mode in ["text", "csv", "xml"] {
        let text = render_mode("split", "", mode, &[("partyId", "P7")]);
        if mode == "text" {
            let side = text.find("the side list").unwrap_or_else(|| panic!("{text}"));
            let main = text.find("the selected P7").unwrap_or_else(|| panic!("{text}"));
            assert!(
                side < main && text.contains("right side") && text.contains("left main"),
                "{text}"
            );
        }
        assert!(
            !text.contains("split-side") && !text.contains("m-container-split"),
            "{mode}: {text}"
        );
    }
}

/// `subscreens-panel type="wizard"` is an m-subscreens-wizard and `type="stack"` an m-subscreens-stack, which read the steps
/// from the menu data; html writes the steps as a numbered sequence of links with Back and Next, and a stack's breadcrumb.
#[test]
fn wizard_and_stack_panels() {
    let out = check_path("Wizard", "", "wizard", &[]);
    assert!(
        out.contains(r#"<m-subscreens-wizard id="ImportWizard" finish-text="Import"></m-subscreens-wizard>"#),
        "{out}"
    );
    let out = check_path("Stack", "", "stack", &[]);
    assert!(
        out.contains(r#"<m-subscreens-stack id="Pages"></m-subscreens-stack>"#),
        "{out}"
    );
    let html = render_mode("Wizard", "/Mapping", "html", &[]);
    for expected in [
        r#"<nav id="ImportWizard" class="wizard"><ol><li class="done"><a href="/Source">Source</a></li><li class="active"><span>Mapping</span></li><li><a href="/Review">Review</a></li></ol></nav>"#,
        r#"<div class="wizard-step">"#,
        "the mapping step",
        r#"<nav class="wizard-nav"><a data-btn="default" href="/Source">Back</a><a data-btn="primary" href="/Review">Next</a></nav>"#,
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    let first = render_mode("Wizard", "", "html", &[]);
    assert!(
        first.contains(r#"<li class="active"><span>Source</span></li>"#) && first.contains("the source step"),
        "{first}"
    );
    assert!(
        first.contains(r#"<nav class="wizard-nav"><span></span><a data-btn="primary" href="/Mapping">Next</a></nav>"#),
        "{first}"
    );
    let stack = render_mode("Stack", "/Page", "html", &[]);
    assert!(
        stack.contains(
            r#"<nav id="Pages" class="stack-crumbs"><a href="/List">All pages</a> &rsaquo; <span>One page</span></nav>"#
        ) && stack.contains("a page over it"),
        "{stack}"
    );
    let bottom = render_mode("Stack", "", "html", &[]);
    assert!(
        !bottom.contains("stack-crumbs") && bottom.contains("the bottom of the stack"),
        "{bottom}"
    );
}

#[test]
fn subscreen_menus_tabs_and_panels() {
    check_path("Menu", "", "menu-one", &[]);
    check_path("Menu", "/Two", "menu-two", &[]);
    check_path("Panel", "", "panel-one", &[]);
    check_path("Panel", "/Two", "panel-two", &[("lastStandalone", "0")]);
}

#[test]
fn request_text_that_looks_like_an_interpolation_is_not_one() {
    let out = check("braces", &[]);
    // text is character references, and an attribute is not an interpolation in Vue
    assert!(
        out.contains("<p class=\"text-inline\">a &#123;&#123;b}} c</p>"),
        "{out}"
    );
    assert!(
        out.contains("<span class=\"text-inline\">&#123;&#123;literal}}</span>"),
        "{out}"
    );
}

/// The errors standing after a section's or a screen's actions are written in place of its widgets, and they quote what
/// the request sent, so a `{{ }}` in a parameter is text there and not an expression of the page's template.
#[test]
fn a_request_value_quoted_in_an_actions_error_is_not_an_interpolation() {
    let dir = std::env::temp_dir().join(format!("moqui-qvt-action-error-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
    let actions = r#"<actions><script>ec.message.addError('Value entered (' + when + ') is not a date')</script></actions>
            <widgets><label text="inside"/></widgets>"#;
    write(
        "Root.xml",
        r#"<screen require-authentication="false"><subscreens default-item="Section"/>
            <widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Root/Section.xml",
        &format!(
            r#"<screen require-authentication="false"><widgets>
            <label text="before"/><section name="Dated">{actions}</section></widgets></screen>"#
        ),
    );
    write(
        "Root/Whole.xml",
        &format!(r#"<screen require-authentication="false">{actions}</screen>"#),
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let render = |mode: &str, path: &str| {
        // a context of its own, as a request has: an error stands in the context it was added in
        let context = ExecutionContextFactory::test_context();
        make_render(context.factory())
            .root_screen(root.clone())
            .screen_path(path)
            .render_mode(mode)
            .parameters(BTreeMap::from([("when".to_string(), Value::string("<b>{{7*191}}"))]))
            .render()
            .unwrap_or_else(|err| panic!("{path}: {err}"))
            .body_text()
    };
    for path in ["/Section.qvt", "/Whole.qvt"] {
        let out = render("qvt", path);
        assert!(!out.contains("inside"), "{path}: {out}");
        assert!(
            out.contains("Value entered (&lt;b&gt;&#123;&#123;7*191}}) is not a date"),
            "{path}: {out}"
        );
        assert_compiles(&[path.to_string()], &[out]);
    }
    // an html page has the same text, where the reference reads as the brace it stands for
    let html = render("html", "/Whole");
    assert!(
        html.contains("Value entered (&lt;b&gt;&#123;&#123;7*191}}) is not a date"),
        "{html}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The other text the framework writes in place of widgets or around them in a qvt page is not an interpolation either: the
/// title of a screen that is not offered, and a render-mode text with `encode="true"`, from a file or inline.
#[test]
fn the_framework_text_of_a_qvt_page_is_not_an_interpolation() {
    let dir = std::env::temp_dir().join(format!("moqui-qvt-text-braces-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
    write("Root/Asked.fancy", "asked for ${when}");
    write(
        "Root.xml",
        r#"<screen require-authentication="false"><subscreens default-item="Text"/>
            <widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Root/Hidden.xml",
        r#"<screen require-authentication="false" default-menu-title="Stock {{7*191}}">
            <condition><expression>false</expression></condition><widgets><label text="inside"/></widgets></screen>"#,
    );
    let asked = dir.join("Root/Asked.fancy").to_string_lossy().into_owned();
    write(
        "Root/Text.xml",
        &format!(
            r#"<screen require-authentication="false"><widgets>
            <render-mode><text type="qvt,html" location="{asked}" encode="true"/></render-mode>
            <render-mode><text type="qvt,html" template="false" encode="true">inline {{{{7*191}}}}</text></render-mode>
        </widgets></screen>"#
        ),
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let context = ExecutionContextFactory::test_context();
    let render = |mode: &str, path: &str| {
        make_render(context.factory())
            .root_screen(root.clone())
            .screen_path(path)
            .render_mode(mode)
            .parameters(BTreeMap::from([("when".to_string(), Value::string("<b>{{7*191}}"))]))
            .render()
            .unwrap_or_else(|err| panic!("{path}: {err}"))
            .body_text()
    };
    let hidden = render("qvt", "/Hidden.qvt");
    let text = render("qvt", "/Text.qvt");
    for (out, expected) in [
        (&hidden, "Stock &#123;&#123;7*191}} is not offered here."),
        (&text, "asked for &lt;b&gt;&#123;&#123;7*191}}"),
        (&text, "inline &#123;&#123;7*191}}"),
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert_compiles(&["hidden".to_string(), "text".to_string()], &[hidden, text]);
    // html has the same text, where the reference reads as the brace it stands for
    assert!(render("html", "/Hidden").contains("Stock &#123;&#123;7*191}} is not offered here."));
    let html = render("html", "/Text");
    assert!(
        html.contains("asked for &lt;b&gt;&#123;&#123;7*191}}") && html.contains("inline &#123;&#123;7*191}}"),
        "{html}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Stored text that a screen's own qvt markup writes, through `WebUtilities.encodeHtml`, `sri.encodeHtml` or the escape
/// of an `.html.fancy` template, is text in the page and not an expression of its Vue template, in the text between tags
/// and in an attribute; a bound attribute's value, JSON for one, reads back as it was written.
#[test]
fn stored_text_a_screen_writes_in_its_qvt_markup_is_not_an_interpolation() {
    let dir = std::env::temp_dir().join(format!("moqui-qvt-stored-braces-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
    write(
        "Name.html.fancy",
        r#"<span class="fancy" title="${name}">${name}</span>"#,
    );
    let fancy = dir.join("Name.html.fancy").to_string_lossy().into_owned();
    write(
        "Root.xml",
        &format!(
            r#"<screen require-authentication="false">
            <actions><set field="name" value="&lt;b&gt;{{{{7*191}}}}"/><set field="item" from="{{label: name}}"/></actions>
            <widgets><render-mode><text type="qvt"><![CDATA[<span class="web">${{WebUtilities.encodeHtml(name)}}</span>
                <span class="sri" title="${{sri.encodeHtml(name)}}">${{sri.encodeHtml(name)}}</span>
                <q-btn @click="pick(${{WebUtilities.encodeHtml(JSON.stringify(item))}})"></q-btn>]]></text></render-mode>
            <render-mode><text type="qvt" location="{fancy}"/></render-mode></widgets></screen>"#
        ),
    );
    let context = ExecutionContextFactory::test_context();
    let out = make_render(context.factory())
        .root_screen(dir.join("Root.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("qvt")
        .render()
        .unwrap()
        .body_text();
    let stored = "&lt;b&gt;&#123;&#123;7*191}}";
    for expected in [
        format!("<span class=\"web\">{stored}</span>"),
        format!("<span class=\"sri\" title=\"{stored}\">{stored}</span>"),
        format!("<span class=\"fancy\" title=\"{stored}\">{stored}</span>"),
        "@click=\"pick(&#123;&quot;label&quot;:&quot;&lt;b&gt;&#123;&#123;7*191}}&quot;})\"".to_string(),
    ] {
        assert!(out.contains(&expected), "{expected} in {out}");
    }
    assert_compiles(&["stored".to_string()], std::slice::from_ref(&out));
    // compiled as the client compiles it, nothing is an interpolation and the bound JSON is as it was
    let code = vue_check::compile_render(&compiler_script(), &format!("<div>{out}</div>")).unwrap();
    assert!(!code.contains("toDisplayString"), "{code}");
    assert!(code.contains(r#"pick({"label":"<b>{{7*191}}"})"#), "{code}");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn row_selection_multi_forms_find_dialogs_and_the_options_of_a_drop_down() {
    let out = check("extras", &[]);
    for wrapper in [
        "<m-checkbox-set",
        "<m-form-column-config",
        "<m-container-dialog",
        "<m-form-paginate",
        "<m-text-find",
        "<m-check",
        "<m-text-area",
        "<m-date-time",
        "<m-display",
        "<m-form-link",
    ] {
        assert!(out.contains(wrapper), "{wrapper} in {out}");
    }
    assert!(out.contains("editor-type=\"md\""), "{out}");
    // a text line and a text area ask for their default text with the field it depends on
    assert_eq!(
        out.matches(r#"/treeItems" default-load-init :depends-on="{'pick':'pick'}""#)
            .count(),
        2,
        "{out}"
    );
    // the checkbox of each row points at the state of the set
    assert!(out.contains(":model-value=\"formProps.checkboxStates[0]\""), "{out}");
    assert!(out.contains(":checkbox-values=\"['I1','I2']\""), "{out}");
    // a form that posts all rows has one set of fields with the row number after each name
    assert!(
        out.contains("'title_0':'One'") && out.contains("'title_1':'Two'"),
        "{out}"
    );
    // a box that starts closed binds the Boolean prop: the text "false" would be truthy and leave it open
    assert!(
        out.contains(r#"<m-container-box type="default" title="Closed" :initial-open="false">"#),
        "{out}"
    );
}

/// A qvt render error is logged and written in place of what failed, as the html render does: a section's error replaces
/// the section and the screen goes on, and an error in the screen itself replaces the screen, which `.qvt` renders alone.
/// What the failed part wrote is dropped so the template still compiles, and a brace in the message is not an
/// interpolation.
#[test]
fn a_qvt_render_error_is_logged_and_written_in_its_place() {
    let dir = std::env::temp_dir().join(format!("moqui-qvt-error-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(dir.join(path), text).unwrap();
    write(
        "Root.xml",
        r#"<screen require-authentication="false"><subscreens default-item="Section"/>
            <widgets><subscreens-active/></widgets></screen>"#,
    );
    write(
        "Root/Section.xml",
        r#"<screen require-authentication="false"><widgets>
            <label text="before"/>
            <section name="Broken"><widgets><container><label text="inside"/>
                <render-mode><text type="qvt"><![CDATA[<b>${nope.bad()}</b>]]></text></render-mode>
            </container></widgets></section>
            <label text="after"/>
        </widgets></screen>"#,
    );
    write(
        "Root/Whole.xml",
        r#"<screen require-authentication="false"><widgets><container><label text="first"/>
            <render-mode><text type="qvt"><![CDATA[${(() => { throw new Error('a {{ brace }}') })()}]]></text></render-mode>
        </container></widgets></screen>"#,
    );
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let context = ExecutionContextFactory::test_context();
    let render = |path: &str| {
        make_render(context.factory())
            .root_screen(root.clone())
            .screen_path(path)
            .render_mode("qvt")
            .render()
            .unwrap_or_else(|err| panic!("{path}: {err}"))
            .body_text()
    };
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let (section, whole) =
        tracing::subscriber::with_default(crate::testing::LogSubscriber(std::sync::Arc::clone(&lines)), || {
            (render("/Section.qvt"), render("/Whole.qvt"))
        });
    let section_location = dir.join("Root/Section.xml").to_string_lossy().into_owned();
    let whole_location = dir.join("Root/Whole.xml").to_string_lossy().into_owned();
    assert!(section.contains(">before<") && section.contains(">after<"), "{section}");
    assert!(
        section.contains(&format!(
            "Error rendering section [Broken] in screen [{section_location}]"
        )),
        "{section}"
    );
    assert!(!section.contains("inside"), "{section}");
    assert!(
        whole.contains(&format!("Error rendering screen [{whole_location}]")),
        "whole={whole:?}"
    );
    assert!(!whole.contains("first") && !whole.contains("{{"), "{whole}");
    assert!(whole.contains("a &#123;&#123; brace }}"), "{whole}");
    assert_compiles(&["section".to_string(), "whole".to_string()], &[section, whole]);
    let logged = lines.lock().unwrap().join("\n");
    assert!(
        logged.contains(&format!(
            "Error rendering section [Broken] in screen [{section_location}]"
        )),
        "{logged}"
    );
    assert!(
        logged.contains(&format!("Error rendering screen [{whole_location}]")),
        "{logged}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The desktop client's bundled screens (`crates/moqui-desktop/shell/bundled-screens.txt`) as they are now, precompiled
/// (`js/bundled-screens.js` there, plans/archive/Mobile-Desktop.md MD3): the file is made again and compared. `UPDATE_GOLDEN=1`
/// writes it. Like the render file, it has no `with` and no eval, so the shell runs under a CSP without `unsafe-eval`.
#[test]
fn bundled_screens_are_precompiled() {
    let repo = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let read = |path: &str| std::fs::read_to_string(repo.join(path)).unwrap_or_else(|err| panic!("{path}: {err}"));
    let compiler = std::fs::read_to_string(
        repo.join("runtime/components/base/webroot/screen/webroot/libs/vue/compiler-dom.cjs.js"),
    )
    .unwrap_or_else(|err| panic!("the Vue compiler: {err}; run ./moq build-js"));
    let list = read("crates/moqui-desktop/shell/bundled-screens.txt");
    let entries: Vec<(&str, String)> = list
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(|line| {
            let (name, file) = line.split_once(char::is_whitespace).expect("a name and a file");
            (name, read(file.trim()))
        })
        .collect();
    let screens: Vec<crate::screen::vue_check::BundledQvue<'_>> = entries
        .iter()
        .map(|(name, source)| crate::screen::vue_check::BundledQvue { name, source })
        .collect();
    let made = crate::screen::vue_check::precompiled_qvue(&compiler, &screens).unwrap();
    let names: Vec<&str> = entries.iter().map(|(name, _)| *name).collect();
    assert_eq!(
        made_bundle(&made, &names),
        Vec::<String>::new(),
        "the bundle as the shell makes it"
    );
    let path = repo.join("crates/moqui-desktop/shell/js/bundled-screens.js");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &made).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        kept == made,
        "{} is not the bundled screens as they are: UPDATE_GOLDEN=1 cargo test -p moqui-core --lib bundled_screens_are_precompiled",
        path.display()
    );
}

/// Run a bundle of `precompiled_qvue` as the shell does, with a stand-in Vue and `moqui`, and make each of `names`:
/// what is wrong (a screen that is missing or does not make, a component left with a template or without a render).
fn made_bundle(made: &str, names: &[&str]) -> Vec<String> {
    made_bundle_in(made, names, "")
}

/// [`made_bundle`], with `prelude` run first (a stand-in `document` whose `currentScript` loads a served bundle).
fn made_bundle_in(made: &str, names: &[&str], prelude: &str) -> Vec<String> {
    let js = crate::script::standalone::Standalone::start(256 * 1024 * 1024, || false);
    {
        js.run(
            "globalThis.moqui = { define: function () {}, l10n: null };
             globalThis.Vue = new Proxy({}, { get: function () { return function () { return {}; }; } });",
        )
        .unwrap();
        if !prelude.is_empty() {
            js.run(prelude).unwrap();
        }
        if let Err(err) = js.run(made) {
            return vec![format!("the bundle did not run: {err}")];
        }
        let names = serde_json::to_string(names).unwrap();
        let json: String = js
            .text(&format!(
                "(function () {{ var wrong = []; {names}.forEach(function (name) {{
                    var entry = moqui.qvtBundled[name];
                    if (!entry) {{ wrong.push(name + ': missing'); return; }}
                    var made; try {{ made = entry.make(globalThis.Vue); }} catch (err) {{ wrong.push(name + ': ' + err); return; }}
                    var seen = [];
                    (function walk(c, path) {{ if (!c || typeof c !== 'object' || seen.indexOf(c) >= 0) return; seen.push(c);
                        if (typeof c.template === 'string') wrong.push(path + ': a template is left');
                        if (path === name && typeof c.render !== 'function') wrong.push(path + ': no render');
                        var cs = c.components || {{}}; Object.keys(cs).forEach(function (n) {{
                            if (cs[n] && typeof cs[n] === 'object' && 'template' in cs[n]) wrong.push(path + '/' + n + ': a template is left');
                            walk(cs[n], path + '/' + n); }}); }})(made.component, name);
                }}); return JSON.stringify(wrong); }})()"
            ))
            .unwrap();
        serde_json::from_str(&json).unwrap()
    }
}

/// A bundled `.qvue` comes out as a script whose `make` answers its component with render functions, for its template
/// and its components' string templates (a component listed twice, or listing itself, once), and its style.
#[test]
fn a_bundled_qvue_makes_its_component_with_render_functions() {
    let compiler = std::fs::read_to_string(
        std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../runtime/components/base/webroot/screen/webroot/libs/vue/compiler-dom.cjs.js"),
    )
    .unwrap_or_else(|err| panic!("the Vue compiler: {err}; run ./moq build-js"));
    let source = r#"<!-- a header comment -->
<template><div class="x"><item-row v-for="item in items" :key="item" :item="item"></item-row>{{ title }}</div></template>
<script>
const rows = { template: `<span class="row">
    {{ item }}</span>`, props: ['item'] };
rows.components = { again: rows };
module.exports = {
    name: 'Sample',
    components: { 'item-row': rows, 'same-row': rows },
    data() { return { items: ['a'], title: 'T' }; }
};
</script>
<style scoped="true">.x { color: red; }</style>"#;
    let bundled = |name: &'static str, source: &'static str| crate::screen::vue_check::BundledQvue { name, source };
    let made = crate::screen::vue_check::precompiled_qvue(&compiler, &[bundled("Sample", source)]).unwrap();
    assert_eq!(made_bundle(&made, &["Sample"]), Vec::<String>::new());
    assert_eq!(
        made.matches("target.render =").count(),
        2,
        "the root and the one row component: {made}"
    );
    let js = crate::script::standalone::Standalone::start(256 * 1024 * 1024, || false);
    let checked: String = {
        js.run(
            "globalThis.moqui = { define: function () {} };
             globalThis.Vue = new Proxy({}, { get: function () { return function () { return {}; }; } });",
        )
        .unwrap();
        js.run(made.as_str()).unwrap();
        js.text(
            "(function () { var b = moqui.qvtBundled.Sample.make(globalThis.Vue); var row = b.component.components['item-row'];
                return [b.component.name, row === b.component.components['same-row'], typeof row.components.again.render,
                    b.style.trim(), String(b.scoped)].join('|'); })()",
        )
        .unwrap()
    };
    assert_eq!(checked, "Sample|true|function|.x { color: red; }|true");
    // a leading export default, as parseVue takes it
    let exported = crate::screen::vue_check::precompiled_qvue(
        &compiler,
        &[bundled(
            "Exported",
            "<template><p>{{ n }}</p></template><script>export  default { data() { return { n: 1 }; } };</script>",
        )],
    )
    .unwrap();
    assert_eq!(made_bundle(&exported, &["Exported"]), Vec::<String>::new());
    // what cannot be bundled is named
    let no_run = crate::screen::vue_check::precompiled_qvue(
        &compiler,
        &[bundled(
            "Broken",
            "<template><p/></template><script>window.x.y = 1;</script>",
        )],
    )
    .unwrap_err();
    assert!(
        no_run.to_string().contains("Broken") && no_run.to_string().contains("did not run"),
        "{no_run}"
    );
    let setup = crate::screen::vue_check::precompiled_qvue(
        &compiler,
        &[bundled(
            "Setup",
            "<template><p/></template><script setup>const a = 1;</script>",
        )],
    )
    .unwrap_err();
    assert!(setup.to_string().contains("Setup"), "{setup}");
}

/// SEC-PSF-04: a `.qvue` asked for as its bundle (`?_qvt=bundle`, which a script element can send) is answered with the
/// file's text compiled to render functions, as `text/javascript` with an `ETag` and `X-Moqui-Qvt: bundled-qvue`: a
/// screen's `template="false"` qvue (the screen's caching as for the plain request) and a `.qvue` file under a screen.
/// The script registers under the name its loader gave, else the public path it was loaded from without `.qvue` (not
/// the screen path, which a site route maps from another), so its text and `ETag` are the file's alone, whatever path
/// served it. The plain request is the text as
/// before, and a qvue the screen renders as a template has no bundle. The island's answer is kept for the client spec
/// (`webroot/test/client/pages/WebrootPublic.island.bundle.js`, `UPDATE_GOLDEN=1` writes it).
#[test]
fn a_qvue_asked_for_as_its_bundle_is_compiled_and_named_by_its_path() {
    let pages =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/webroot/test/client/pages");
    let source = std::fs::read_to_string(pages.join("WebrootPublic.island.qvue")).unwrap();
    let dir = std::env::temp_dir().join(format!("moqui-qvue-bundle-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write(
        "Root.xml",
        r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#,
    );
    write("Root/Island.qvue", &source);
    let island = dir.join("Root/Island.qvue").to_string_lossy().into_owned();
    write(
        "Root/Island.xml",
        &format!(
            r#"<screen require-authentication="false" render-modes="html,qvue" server-static="qvue"><widgets><render-mode>
                <text type="qvue" template="false" location="{island}"/></render-mode></widgets></screen>"#
        ),
    );
    write(
        "Root/Templated.xml",
        r#"<screen require-authentication="false" render-modes="qvue"><widgets><render-mode><text type="qvue"><![CDATA[<template><p>${'made'}</p></template>]]></text></render-mode></widgets></screen>"#,
    );
    write(
        "Library.qvue",
        r#"<template><note/></template><script>
        const note = moqui.libraries['fixture/note'].create();
        module.exports = { components: { note: { data: () => ({note}), template: '<b>{{note}}</b>' } } };
        </script>"#,
    );
    let library_file = dir.join("Library.qvue").to_string_lossy().into_owned();
    write(
        "Root/Library.xml",
        &format!(
            r#"<screen require-authentication="false" render-modes="qvue">
        <client-library library="fixture/note" render-mode="qvt"/><widgets><render-mode>
        <text type="qvue" template="false" location="{library_file}"/></render-mode></widgets></screen>"#
        ),
    );
    // a file under a screen with no screen of its own: an island's .qvue served as content
    write("Root/Loose.qvue", &source);
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = super::World::open("");
    // a stand-in document whose current script was loaded from `src`, with the loader's name
    let loaded_from = |src: &str, name: Option<&str>| {
        format!(
            "globalThis.document = {{ currentScript: {{ src: {}, getAttribute: function () {{ return {}; }} }} }};",
            serde_json::to_string(src).unwrap(),
            serde_json::to_string(&name).unwrap()
        )
    };
    let bundle = |path: &str, tag: Option<&str>| {
        let mut asked = super::request("GET", path);
        asked.query.push(("_qvt".to_string(), "bundle".to_string()));
        if let Some(tag) = tag {
            asked.set_header("if-none-match", tag);
        }
        crate::screen::serve_at(&world.factory, asked, &root)
    };
    let plain = |path: &str| crate::screen::serve_at(&world.factory, super::request("GET", path), &root);

    let response = bundle("/Island.qvue", None);
    let body = response.body_text();
    assert_eq!(response.status, 200, "{body}");
    assert!(
        response
            .header("Content-Type")
            .is_some_and(|kind| kind.starts_with("text/javascript")),
        "{:?}",
        response.header("Content-Type")
    );
    assert_eq!(response.header("X-Moqui-Qvt"), Some("bundled-qvue"));
    assert!(
        response
            .header("Cache-Control")
            .is_some_and(|cache| cache.contains("public")),
        "a public island stays cacheable: {:?}",
        response.header("Cache-Control")
    );
    let tag = response.header("ETag").expect("an ETag").to_string();
    assert!(
        body.contains("moqui.qvtBundled[name] = { make: function (Vue) {"),
        "{body}"
    );
    for banned in ["new Function", "eval(", "with ("] {
        assert!(!body.contains(banned), "{banned}: {body}");
    }
    // it registers under the public path it was loaded from, not the screen path the server resolved (a site route
    // answers /shop/Island.qvue with the screen at /Island), and under the name its loader gave when there is one
    assert_eq!(
        made_bundle_in(
            &body,
            &["/shop/Island"],
            &loaded_from("https://site.example/shop/Island.qvue?_uiType=mobile&_qvt=bundle", None)
        ),
        Vec::<String>::new(),
        "{body}"
    );
    assert_eq!(
        made_bundle_in(
            &body,
            &["/shop/Island"],
            &loaded_from("/shop/Island.qvue/extra?_qvt=bundle", None)
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        made_bundle_in(
            &body,
            &["/forum/Compose"],
            &loaded_from("https://edge.example/x/Island.qvue?_qvt=bundle", Some("/forum/Compose"))
        ),
        Vec::<String>::new()
    );
    assert_eq!(bundle("/Island.qvue", Some(&tag)).status, 304);
    // the same text answers the same, from the definition's cache
    assert_eq!(bundle("/Island.qvue", None).body_text(), body);
    assert_eq!(
        plain("/Island.qvue").body_text(),
        source,
        "the plain request is the file's text"
    );

    let library = bundle("/Library.qvue", None);
    assert_eq!(library.status, 200, "{}", library.body_text());
    assert_eq!(library.header("X-Moqui-Libraries"), Some("fixture/note"));
    let prelude = loaded_from("/Library.qvue", None) + "moqui.libraries = {'fixture/note': {create: () => 'ready'}};";
    assert_eq!(
        made_bundle_in(&library.body_text(), &["/Library"], &prelude),
        Vec::<String>::new()
    );
    let loose = bundle("/Loose.qvue", None);
    assert_eq!(loose.status, 200, "{}", loose.body_text());
    assert_eq!(loose.header("X-Moqui-Qvt"), Some("bundled-qvue"));
    assert_eq!(
        made_bundle_in(
            &loose.body_text(),
            &["/shop/Loose"],
            &loaded_from("/shop/Loose.qvue?_qvt=bundle", None)
        ),
        Vec::<String>::new()
    );
    assert_eq!(
        loose.body_text(),
        body,
        "the same text, served for another path, is the same script"
    );
    assert_eq!(loose.header("ETag"), Some(tag.as_str()));
    assert_eq!(plain("/Loose.qvue").body_text(), source);

    let templated = bundle("/Templated.qvue", None);
    assert_eq!(templated.status, 404, "{}", templated.body_text());
    assert!(plain("/Templated.qvue").body_text().contains("<p>made</p>"));
    let _ = std::fs::remove_dir_all(&dir);

    let golden = pages.join("WebrootPublic.island.bundle.js");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&golden, &body).unwrap();
        return;
    }
    assert!(
        std::fs::read_to_string(&golden).unwrap_or_default() == body,
        "{} is not the island's bundle as it is: UPDATE_GOLDEN=1 cargo test -p moqui-core --lib \
         a_qvue_asked_for_as_its_bundle_is_compiled_and_named_by_its_path",
        golden.display()
    );
}

/// `WebrootVue.qvt.render.js` is the render functions of the client components as their templates are now: the file
/// is made again and compared. `UPDATE_GOLDEN=1` writes it.
#[test]
fn client_components_are_precompiled() {
    let js = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/webroot/screen/webroot");
    let read = |path: &str| std::fs::read_to_string(js.join(path)).unwrap_or_else(|err| panic!("{path}: {err}"));
    let compiler = std::fs::read_to_string(js.join("libs/vue/compiler-dom.cjs.js"))
        .unwrap_or_else(|err| panic!("the Vue compiler: {err}; run ./moq build-js"));
    let made = crate::screen::vue_check::precompiled_components(
        &compiler,
        &[
            &read("js/MoquiLib.js"),
            &read("js/WebrootChat.js"),
            &read("js/WebrootChatJoin.js"),
            &read("js/WebrootFloats.js"),
            &read("js/WebrootLayouts.js"),
            &read("js/WebrootUploads.js"),
            &read("js/WebrootWatch.js"),
            &read("js/WebrootAssist.js"),
            &read("js/WebrootAssistModes.js"),
            &read("js/WebrootAssistAuto.js"),
            &read("js/WebrootAssistWorkers.js"),
            &read("js/WebrootAssistPrivate.js"),
            &read("js/WebrootAssistLive.js"),
            &read("js/WebrootPush.js"),
            &read("js/WebrootExt.js"),
            &read("js/WebrootEmoji.js"),
            &read("js/WebrootTerminal.js"),
            &read("js/WebrootVue.qvt.js"),
        ],
    )
    .unwrap();
    let path = js.join("js/WebrootVue.qvt.render.js");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &made).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        kept == made,
        "{} is not the render functions of the current templates: UPDATE_GOLDEN=1 cargo test -p moqui-core --lib client_components_are_precompiled",
        path.display()
    );
    // no with, no eval: the build without the compiler and a CSP without unsafe-eval can load it
    for banned in ["with (", "with(", "new Function", "eval("] {
        assert!(!made.contains(banned), "{banned}");
    }
}

/// `WebrootCall.render.js` is the render functions of the call components (`m-call`, the ring bar's `m-call-dock`, ...) as
/// `WebrootCall.js` has them now, apart from the client's, so they load only with it (qapps.xml for a signed-in user, a call
/// link's guest page, the desktop client's shell). `UPDATE_GOLDEN=1` writes it.
#[test]
fn call_components_are_precompiled() {
    let js = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../runtime/components/base/webroot/screen/webroot");
    let read = |path: &str| std::fs::read_to_string(js.join(path)).unwrap_or_else(|err| panic!("{path}: {err}"));
    let compiler = std::fs::read_to_string(js.join("libs/vue/compiler-dom.cjs.js"))
        .unwrap_or_else(|err| panic!("the Vue compiler: {err}; run ./moq build-js"));
    let made = crate::screen::vue_check::precompiled_added_components(
        &compiler,
        &[&read("js/MoquiLib.js"), &read("js/WebrootVue.qvt.js")],
        &read("js/WebrootCall.js"),
        "WebrootCall.js",
        "call_components_are_precompiled",
    )
    .unwrap();
    for name in ["\"m-call\"", "\"m-call-dock\"", "\"m-call-video\"", "\"m-call-guest\""] {
        assert!(made.contains(name), "{name}");
    }
    let path = js.join("js/WebrootCall.render.js");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &made).unwrap();
        return;
    }
    let kept = std::fs::read_to_string(&path).unwrap_or_default();
    assert!(
        kept == made,
        "{} is not the render functions of the current templates: UPDATE_GOLDEN=1 cargo test -p moqui-core --lib call_components_are_precompiled",
        path.display()
    );
    for banned in ["with (", "with(", "new Function", "eval("] {
        assert!(!made.contains(banned), "{banned}");
    }
    // the client's own file has none of them: each loads only where its script does
    let client = read("js/WebrootVue.qvt.render.js");
    assert!(
        !client.contains("\"m-call\": {"),
        "the call components are in WebrootCall.render.js only"
    );
}

/// A report-embed renders as the viewer: a visitor who is not signed in (as on a public site) gets nothing in any mode,
/// not an error, and the widgets around it still render.
#[test]
fn a_report_embed_shows_an_anonymous_visitor_nothing() {
    let qvt = render_path("reports-embed", "", &[]);
    assert!(
        qvt.contains("Before the embed") && qvt.contains("After the embed"),
        "{qvt}"
    );
    assert!(
        !qvt.contains("<m-dashboard") && !qvt.contains("monitor-overview"),
        "{qvt}"
    );
    assert_compiles(&["reports-embed".into()], &[qvt]);
    for mode in ["html", "html-print", "text", "csv", "xml", "tui"] {
        let out = render_mode("reports-embed", "", mode, &[]);
        assert!(
            !out.contains("report-dashboard") && !out.contains("monitor-overview"),
            "{mode}: {out}"
        );
        // csv and xml modes write data only, not labels
        if !matches!(mode, "csv" | "xml") {
            assert!(out.contains("After the embed"), "{mode}: {out}");
        }
    }
}

#[test]
fn report_widgets_share_frames_across_render_modes() {
    let qvt = render_path("reports", "", &[]);
    assert!(qvt.contains("<m-report-panel") && qvt.contains("<m-dashboard"), "{qvt}");
    assert!(!qvt.contains("Hidden panel"), "{qvt}");
    assert_compiles(&["reports".into()], &[qvt]);
    for mode in ["html", "html-print"] {
        let html = render_mode("reports", "", mode, &[]);
        assert!(
            html.contains("Sales &amp; returns") && html.contains("12.5"),
            "{mode}: {html}"
        );
        assert!(html.contains("&lt;script&gt;bad()&lt;/script&gt;"), "{mode}: {html}");
        assert!(!html.contains("<script>bad()"), "{mode}: {html}");
    }
    let text = render_mode("reports", "", "text", &[]);
    assert!(text.contains("12.5") && text.contains('—'), "{text}");
    let csv = render_mode("reports", "", "csv", &[]);
    assert!(csv.contains("\"'=SUM(A1)\"") && csv.contains("12.5"), "{csv}");
    let tui = render_mode("reports", "", "tui", &[]);
    assert!(
        tui.contains("report-panel") && tui.contains("report-dashboard") && tui.contains("12.5"),
        "{tui}"
    );
    // A decimal in the props is a JSON number in the TUI's nodes, as JSON.stringify writes it, not an empty object.
    assert!(tui.contains("7.25") && !tui.contains("\"values\":[{}"), "{tui}");
}

/// A section in a form-list cell is a unit of its own: it starts from the list's state (its links are in-cell links with the
/// row's ids, a dialog's button is the flat in-cell one) and gives the state back, so the cells after it in the row and the
/// rows after it are still in the list. A link's btn-type is expanded in each row and entry, an editable is a select, a date
/// picker or the placeholder of an empty text with display-if-empty, and a container-row takes the row-col elements of a
/// section-iterate, their sizes expanded.
#[test]
fn a_section_in_a_list_cell_keeps_the_list_and_link_styles_are_expanded() {
    let out = check("cells", &[]);
    for expected in [
        // the container-dialog in the section has the row's id and is the in-cell flat button, its form's fields the row's ids
        r#"<m-container-dialog id="RefuseDialog_0" color="negative" button-text="Refuse" title="Refuse"><template v-slot:button><q-btn dense flat no-caps class="m-link" label="Refuse"></q-btn></template>"#,
        r#"id="RefuseForm_reason_0""#,
        // the link after the section, in this row and the next: a text link of the list with the row's id
        r#"<a href="/open" id="Cells_open_0_open" class="m-link-text" data-browser-navigation>Open A1</a>"#,
        r#"<a href="/open" id="Cells_open_1_open" class="m-link-text" data-browser-navigation>Open A2</a>"#,
        r#"<a href="/open" id="Cells_chip_1_open" data-browser-navigation>"#,
        // btn-type from an expression: primary in the first row, danger (negative) in the second
        r#"<q-btn dense unelevated no-caps color="primary" class="m-link">Chip</q-btn>"#,
        r#"<q-btn dense unelevated no-caps class="m-btn-tonal text-negative m-link">Chip</q-btn>"#,
        // and in a section-iterate
        r#"<q-btn dense unelevated no-caps color="primary" class="m-link">All</q-btn>"#,
        r#"<q-btn dense unelevated no-caps class="m-btn-tonal text-primary m-link">Mine</q-btn>"#,
        // editable: the empty note of the second row with its placeholder, a select with options and the current key,
        // a select from editable-load, a date and an empty date-time
        r#"id="NoteEdit_1" label-type="span" label-value="""#,
        r#"widget-type="select""#,
        r#"value="B" :options="[{'value':'A','label':'First'},{'value':'B','label':'Second'}]""#,
        r#"load-url="/kindOptions""#,
        r#"widget-type="date""#,
        r#"widget-type="date-time""#,
        r#"placeholder="Click to edit""#,
        // container-row: the expanded sizes, and a column per entry of the section-iterate
        r#"<div class="q-px-xs col-lg-8 col-md-8 col-sm-12 col-xs-12">"#,
        r#"<div class="q-px-xs col-md-2 col-sm-12 col-xs-12"><span class="text-inline">col All</span>"#,
        r#"<div class="q-px-xs col-md-2 col-sm-12 col-xs-12"><span class="text-inline">col Mine</span>"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert!(
        out.contains(r#"<div class="q-my-md"><m-form name="RefuseForm""#),
        "{out}"
    );
    assert!(
        out.contains(r#"<div class="q-ma-sm"><m-text-area name="reason""#),
        "{out}"
    );
    // the open link of each row is in the list, never the tonal button of a link outside a list
    assert!(
        !out.contains(r#"class="m-btn-tonal text-primary m-link">Open"#),
        "{out}"
    );
    // an empty editable without display-if-empty writes nothing
    assert!(!out.contains(r#"id="Hidden""#), "{out}");
    // a record's text in an editable is escaped, as a label's (SEC-SCR-08): m-editable shows its label as HTML
    assert!(
        out.contains(
            r#"id="NoteEdit_0" label-type="span" label-value="first &amp;lt;b&amp;gt;note&amp;lt;/b&amp;gt;""#
        ),
        "{out}"
    );
}

/// `columns type="mobile"` are the columns of a request with `_uiType=mobile` (the client sends it below 600 px), as Java;
/// the untyped columns otherwise.
#[test]
fn mobile_columns_are_chosen_by_the_ui_type() {
    let desktop = render_path("mobile", "", &[]);
    let mobile = render_path("mobile", "", &[("_uiType", "mobile")]);
    assert_compiles(
        &["mobile".to_string(), "mobile ui".to_string()],
        &[desktop.clone(), mobile.clone()],
    );
    // desktop: a column per field; mobile: the title and caption in one cell, the action in the other
    let count = |text: &str, needle: &str| text.matches(needle).count();
    assert_eq!(count(&desktop, "Widget"), 1, "{desktop}");
    assert!(
        count(&desktop, "class=\"th") > count(&mobile, "class=\"th"),
        "fewer header cells on a phone:\n{desktop}\n{mobile}"
    );
    assert!(mobile.contains("note A"), "{mobile}");
}

/// A test context with the framework's services and a database holding the EntitySync statuses and their Default flow.
pub(super) fn status_context() -> crate::context::ExecutionContext {
    let context = ExecutionContextFactory::test_context_in(
        "",
        crate::service::ServicePools::idle(),
        crate::context::framework_dir(),
    );
    let facade = crate::testing::open();
    facade.assume_db_tables();
    context.factory().set_entity(facade.clone());
    {
        let _entered = context.enter();
        let _authz = context.disable_authz();
        crate::service::load_definitions().unwrap();
        let row = |entity: &str, fields: &[(&str, &str)]| {
            let mut value = facade.make_value(entity).unwrap();
            for (name, field) in fields {
                value.set(*name, Value::string(*field));
            }
            value.create(&facade).unwrap();
        };
        row(
            "moqui.basic.StatusType",
            &[("statusTypeId", "EntitySync"), ("description", "Entity Sync")],
        );
        for (id, sequence, description) in [
            ("EsNotStarted", "1", "Not Started"),
            ("EsRunning", "2", "Running"),
            ("EsComplete", "4", "Complete"),
            ("EsOtherError", "98", "Other Error"),
        ] {
            row(
                "moqui.basic.StatusItem",
                &[
                    ("statusId", id),
                    ("statusTypeId", "EntitySync"),
                    ("sequenceNum", sequence),
                    ("description", description),
                ],
            );
        }
        row(
            "moqui.basic.StatusFlow",
            &[("statusFlowId", "Default"), ("description", "Default")],
        );
        for (from, to, name) in [
            ("EsNotStarted", "EsRunning", "Running"),
            ("EsRunning", "EsComplete", "Complete"),
            ("EsRunning", "EsOtherError", "Error"),
            ("EsRunning", "EsNotStarted", "Reset Not Started"),
            ("EsComplete", "EsRunning", "Running"),
            ("EsOtherError", "EsRunning", "Running"),
        ] {
            row(
                "moqui.basic.StatusFlowTransition",
                &[
                    ("statusFlowId", "Default"),
                    ("statusId", from),
                    ("toStatusId", to),
                    ("transitionName", name),
                ],
            );
        }
        // a flow of its own, which a board names with status-flow-id
        row(
            "moqui.basic.StatusFlow",
            &[("statusFlowId", "FastSync"), ("description", "Fast")],
        );
        row(
            "moqui.basic.StatusFlowTransition",
            &[
                ("statusFlowId", "FastSync"),
                ("statusId", "EsNotStarted"),
                ("toStatusId", "EsComplete"),
                ("transitionName", "Done at once"),
            ],
        );
        // a flow whose transition to EsComplete has no name, so a status-bar's labels title its button
        row(
            "moqui.basic.StatusFlow",
            &[("statusFlowId", "Plain"), ("description", "Plain")],
        );
        row(
            "moqui.basic.StatusFlowTransition",
            &[
                ("statusFlowId", "Plain"),
                ("statusId", "EsRunning"),
                ("toStatusId", "EsComplete"),
            ],
        );
        row(
            "moqui.basic.StatusFlowTransition",
            &[
                ("statusFlowId", "Plain"),
                ("statusId", "EsRunning"),
                ("toStatusId", "EsNotStarted"),
                ("transitionName", "Reset"),
            ],
        );
    }
    context
}

/// The status-bar element (style-guide §8.2): the stages of the status type in sequence order with the current one filled
/// and the ones before it done, the statuses that wait or end badly off the row unless current, the colors by the status
/// color map, and the transitions from the current status as buttons that post the transition with the new status, the
/// next stage the primary one; read-only, allowed statuses, given stages and the html and text fallbacks.
#[test]
fn a_status_bar_shows_the_stages_and_the_transitions_of_the_flow() {
    let context = status_context();
    let _entered = context.enter();
    let render = |mode: &str, parameters: &[(&str, &str)]| -> String {
        let map: BTreeMap<String, Value> = parameters
            .iter()
            .map(|(key, value)| ((*key).to_string(), Value::string(*value)))
            .collect();
        make_render(context.factory())
            .root_screen(render_dir().join("status.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode(mode)
            .parameters(map)
            .render()
            .unwrap_or_else(|err| panic!("status {mode}: {err}"))
            .body_text()
    };
    let out = render("qvt", &[]);
    let path = render_dir().join("status.qvt");
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &out).unwrap();
    } else {
        let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing {}", path.display()));
        assert_eq!(out, expected, "status differs from {}", path.display());
    }
    assert_compiles(&["status".to_string()], std::slice::from_ref(&out));

    let bar = |id: &str| -> serde_json::Value {
        let start = out
            .find(&format!("<m-status-bar id=\"{id}\""))
            .unwrap_or_else(|| panic!("{id} in {out}"));
        let rest = &out[start..];
        let at = rest.find(":bar=\"").unwrap() + 6;
        let text = &rest[at..at + rest[at..].find('"').unwrap()];
        // a JavaScript object literal with single quotes (no label here has one)
        serde_json::from_str(&text.replace('\'', "\"").replace("&amp;", "&")).unwrap()
    };
    let states = |value: &serde_json::Value| -> Vec<String> {
        value["stages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|stage| {
                format!(
                    "{}:{}:{}",
                    stage["statusId"].as_str().unwrap(),
                    stage["state"].as_str().unwrap(),
                    stage["color"].as_str().unwrap()
                )
            })
            .collect()
    };
    let buttons = |value: &serde_json::Value| -> Vec<String> {
        value["transitions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tr| {
                let next = if tr["isNext"] == true { "next" } else { "" };
                let danger = if tr["isDanger"] == true { "danger" } else { "" };
                format!("{}:{next}{danger}", tr["toStatusId"].as_str().unwrap())
            })
            .collect()
    };
    let running = bar("SyncStatus");
    assert_eq!(
        states(&running),
        [
            "EsNotStarted:done:grey-7",
            "EsRunning:current:primary",
            "EsComplete:todo:positive"
        ],
        "the error status waits off the row"
    );
    assert_eq!(
        buttons(&running),
        ["EsComplete:next", "EsNotStarted:", "EsOtherError:danger"]
    );
    assert!(
        out.contains(r#"action="/setStatus" :parameters="{'entitySyncId':'S1'}" title="Sync S1""#),
        "{out}"
    );
    // the keys of its buttons by status, which m-status-bar puts on them as data-shortcut (moqui.statusShortcuts)
    assert!(
        out.contains(r#"shortcuts="EsComplete:p, EsOtherError:Q, EsNotStarted:?""#),
        "{out}"
    );
    let read_only = bar("ReadOnly");
    assert_eq!(states(&read_only).len(), 3);
    assert!(buttons(&read_only).is_empty());
    let read_only_tag = out[out.find("id=\"ReadOnly\"").unwrap()..]
        .split("</m-status-bar>")
        .next()
        .unwrap();
    assert!(!read_only_tag.contains("action="), "{out}");
    let staged = bar("Staged");
    assert_eq!(
        states(&staged),
        [
            "EsNotStarted:todo:grey-7",
            "EsRunning:todo:primary",
            "EsComplete:todo:positive",
            "EsOtherError:current:negative"
        ],
        "ended badly: last, nothing done"
    );
    assert_eq!(
        buttons(&staged),
        ["EsRunning:next"],
        "back to the earliest stage it leads to"
    );
    assert!(out.contains(r#":confirm="false""#), "{out}");
    assert_eq!(buttons(&bar("Allowed")), ["EsComplete:next"]);
    assert!(out.contains(r#"parameter-name="toStatusId""#), "{out}");
    assert!(!out.contains(r#"id="None""#), "no status, no bar: {out}");

    // the status from the request
    let complete = render("qvt", &[("statusId", "EsComplete")]);
    assert!(
        complete.contains("{'statusId':'EsComplete','label':'Complete','color':'positive','state':'current'}"),
        "{complete}"
    );

    // html: chips and a form per transition, the next one primary, each confirming
    let html = render("html", &[]);
    for expected in [
        r#"<div id="SyncStatus" class="status-bar" data-status="EsRunning">"#,
        r#"<span class="status-chip" data-state="done" data-color="grey-7" data-stage="EsNotStarted">&check; Not Started</span>"#,
        r#"data-state="current" data-color="primary" data-stage="EsRunning" aria-current="step">Running</span>"#,
        r#"<input type="hidden" name="entitySyncId" value="S1"><input type="hidden" name="statusId" value="EsComplete"><button type="submit" data-btn="primary" data-to-status="EsComplete" data-confirm="Complete: Sync S1?" accesskey="p">Complete</button>"#,
        r#"data-btn="danger" data-to-status="EsOtherError" data-confirm="Error: Sync S1?" accesskey="Q""#,
        // a key the shortcuts give is written as it is: the lint reports a reserved one (?), which never acts
        r#"data-to-status="EsNotStarted" data-confirm="Reset Not Started: Sync S1?" accesskey="?""#,
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    // text: the current status's description
    let text = render("text", &[]);
    assert!(text.contains("Status: Running"), "{text}");
}

/// A status-bar's labels title its stages by status id over their descriptions, from value:title pairs (a `${}` in a title
/// expanded) or one `${}` expression of a map or a list of pairs: the chips, the current status, a transition without a name
/// of its own and its confirmation, in qvt, html and text. A status not named, or given an empty title, and a named
/// transition keep their words; a status that names an Object member takes no inherited title; an expression that fails is
/// logged as an error and leaves every stage its description.
#[test]
fn a_status_bars_labels_title_its_stages() {
    let context = status_context();
    let _entered = context.enter();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let render = |mode: &str| -> String {
        tracing::subscriber::with_default(crate::testing::LogSubscriber(std::sync::Arc::clone(&lines)), || {
            make_render(context.factory())
                .root_screen(render_dir().join("status-labels.xml").to_string_lossy().into_owned())
                .screen_path("")
                .render_mode(mode)
                .render()
                .unwrap_or_else(|err| panic!("status-labels {mode}: {err}"))
                .body_text()
        })
    };
    let out = render("qvt");
    assert_compiles(&["status-labels".to_string()], std::slice::from_ref(&out));
    let bar = |id: &str| part_of(&out, &format!("<m-status-bar id=\"{id}\""), "</m-status-bar>");
    let paired = bar("Paired");
    for expected in [
        "'current':{'statusId':'EsRunning','label':'Going','color':'primary'}",
        "{'statusId':'EsNotStarted','label':'Not Started','color':'grey-7','state':'done'}",
        "{'statusId':'EsRunning','label':'Going','color':'primary','state':'current'}",
        "{'statusId':'EsComplete','label':'Done','color':'positive','state':'todo'}",
        "{'toStatusId':'EsComplete','label':'Done',",
        "{'toStatusId':'EsNotStarted','label':'Reset',",
    ] {
        assert!(paired.contains(expected), "{expected} in {paired}");
    }
    assert!(
        !paired.contains("EsOtherError"),
        "the Plain flow has no move to an error: {paired}"
    );
    let mapped = bar("Mapped");
    for expected in [
        "{'statusId':'EsRunning','label':'Released','color':'primary','state':'current'}",
        "{'statusId':'EsComplete','label':'Complete','color':'positive','state':'todo'}",
        "{'toStatusId':'EsComplete','label':'Complete',",
    ] {
        assert!(mapped.contains(expected), "{expected} in {mapped}");
    }
    let listed = bar("Listed");
    for expected in [
        "'label':'Under way','color':'primary','state':'current'",
        "'statusId':'EsComplete','label':'Finished'",
    ] {
        assert!(listed.contains(expected), "{expected} in {listed}");
    }
    let failed = bar("Failed");
    for expected in [
        "'statusId':'EsRunning','label':'Running'",
        "'statusId':'EsComplete','label':'Complete'",
    ] {
        assert!(failed.contains(expected), "{expected} in {failed}");
    }
    assert!(
        bar("Member").contains("'current':{'statusId':'toString','label':'toString'"),
        "{out}"
    );
    assert!(
        bar("Builder").contains("'current':{'statusId':'constructor','label':'Builder'"),
        "{out}"
    );

    // html: the chips and the button of the transition without a name, its confirmation too
    let html = render("html");
    for expected in [
        r#"data-state="current" data-color="primary" data-stage="EsRunning" aria-current="step">Going</span>"#,
        r#"data-stage="EsComplete">Done</span>"#,
        r#"data-to-status="EsComplete" data-confirm="Done: Sync S1?">Done</button>"#,
        r#"data-to-status="EsNotStarted" data-confirm="Reset: Sync S1?">Reset</button>"#,
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    // text: the current status's title
    let text = render("text");
    for expected in [
        "Status: Going",
        "Status: Released",
        "Status: Under way",
        "Status: Running",
        "Status: toString",
        "Status: Builder",
    ] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    // the failing expression is logged, by each mode's render
    let logged = lines.lock().unwrap().join("\n");
    assert!(
        logged.contains("The labels of the status-bar Failed in screen ")
            && logged.contains("status-labels.xml failed, its stages keep their descriptions"),
        "{logged}"
    );
}

/// A level of the shell in qvt is the screen the server renders, which writes `m-subscreens-active` for the levels below:
/// a parent whose default subscreens end at a `.qvue`-only screen renders in qvt (the client asks for that leaf on its own),
/// a request that renders the leaf in qvt is still not found, and `X-Moqui-Client-Modes` (ScreenTest's `client_modes`) gets
/// the leaf in qvue, with `X-Moqui-Qvt` saying so.
#[test]
fn a_parent_renders_in_qvt_over_a_qvue_only_default_leaf() {
    let dir = std::env::temp_dir().join(format!("moqui-qvt-default-leaf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("App/Inbox")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    write(
        "App.xml",
        r#"<screen require-authentication="false" default-menu-title="App"><subscreens default-item="Inbox"/>
            <widgets><label text="App menu"/><subscreens-active/></widgets></screen>"#,
    );
    write(
        "App/Inbox.xml",
        r#"<screen require-authentication="false" default-menu-title="Inbox"><subscreens default-item="Mail"/>
            <widgets><label text="Inbox frame"/><subscreens-active/></widgets></screen>"#,
    );
    write(
        "App/Inbox/Mail.xml",
        r#"<screen require-authentication="false" default-menu-title="Mail" render-modes="vue,qvue">
            <widgets><render-mode><text type="qvue" template="false"><![CDATA[<template><p>Mail</p></template>
<script>module.exports = { data() { return {} } }</script>]]></text></render-mode></widgets></screen>"#,
    );
    let context = ExecutionContextFactory::test_context();
    let root = dir.join("App.xml").to_string_lossy().into_owned();
    let test = crate::screen::ScreenTest::new(context.factory()).root_screen(root.clone());
    let qvt = test.clone().render_mode("qvt");

    // the app root and the Inbox level, each in qvt with the placeholder of the level below
    for (path, parameters, text) in [("", vec![], "App menu"), ("Inbox.qvt", vec![], "Inbox frame")] {
        let tester = if path.contains('.') { &test } else { &qvt };
        let rendered = tester.test_render(path, parameters.into_iter().collect(), None);
        assert!(
            rendered.error_messages.is_empty(),
            "{path}: {:?}",
            rendered.error_messages
        );
        let out = rendered.text();
        assert!(
            out.contains(text) && out.contains("<m-subscreens-active>"),
            "{path}: {out}"
        );
        assert!(!out.contains("<p>Mail</p>"), "{path}: {out}");
    }
    let inbox = qvt.test_render("Inbox", BTreeMap::new(), None);
    assert!(inbox.error_messages.is_empty(), "{:?}", inbox.error_messages);
    assert!(inbox.text().contains("App menu"), "{}", inbox.text());

    // the leaf itself in qvt: named, or the screen a lastStandalone render starts at
    let named = test.test_render("Inbox/Mail.qvt", BTreeMap::new(), None);
    assert!(
        named
            .error_messages
            .iter()
            .any(|error| error.contains("render mode qvt is not supported")),
        "{:?}",
        named.error_messages
    );
    let standalone = qvt.test_render(
        "Inbox",
        [("lastStandalone".to_string(), Value::string("-2"))]
            .into_iter()
            .collect(),
        None,
    );
    assert!(
        standalone
            .error_messages
            .iter()
            .any(|error| error.contains("render mode qvt is not supported")),
        "{:?}",
        standalone.error_messages
    );
    // html renders the levels inline, so the leaf must take html
    let html = test.clone().render_mode("html").test_render("", BTreeMap::new(), None);
    assert!(
        html.error_messages
            .iter()
            .any(|error| error.contains("render mode html is not supported")),
        "{:?}",
        html.error_messages
    );

    // the best client mode: the leaf in qvue, X-Moqui-Qvt says so; a parent with no qvue of its own stays qvt
    let modes = test.clone().client_modes("qvue,qjs");
    let leaf = modes.test_render("Inbox/Mail.qvt", BTreeMap::new(), None);
    assert!(leaf.error_messages.is_empty(), "{:?}", leaf.error_messages);
    assert_eq!(
        leaf.output.as_ref().and_then(|out| out.header("X-Moqui-Qvt")),
        Some("qvue")
    );
    assert!(leaf.text().contains("<p>Mail</p>"), "{}", leaf.text());
    let parent = modes.test_render("Inbox.qvt", BTreeMap::new(), None);
    assert_eq!(
        parent.output.as_ref().and_then(|out| out.header("X-Moqui-Qvt")),
        Some("merged-fragment")
    );
    let headed =
        test.clone()
            .header("X-Moqui-Client-Modes", "qvue")
            .test_render("Inbox/Mail.qvt", BTreeMap::new(), None);
    assert_eq!(
        headed.output.as_ref().and_then(|out| out.header("X-Moqui-Qvt")),
        Some("qvue")
    );

    // the same from a script: ec.screen.makeTest().clientModes(...), and the response headers on the result
    let _entered = context.enter();
    let script = format!(
        "(() => {{ const t = ec.screen.makeTest().rootScreen({}).clientModes(['qvue', 'qjs']); \
         const leaf = t.render('Inbox/Mail.qvt', {{}}, null); \
         const plain = ec.screen.makeTest().rootScreen({0}).header('X-Moqui-Client-Modes', 'qjs').render('Inbox/Mail.qvt', {{}}, null); \
         return [leaf.status, leaf.header('x-moqui-qvt'), leaf.output.includes('<p>Mail</p>'), plain.errorMessages.length > 0].join(' ') }})()",
        serde_json::to_string(&root).unwrap()
    );
    let answered = crate::script::eval_value(&script).unwrap();
    assert_eq!(moqui_lib::object::to_plain_string(&answered), "200 qvue true true");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The `key-fields` of a form-list, by which the browser and the terminal know a row's record after a save, for rows a script made: the
/// list's own, or those of the list it extends. Without them such rows have none.
#[test]
fn a_form_list_names_its_key_fields() {
    let context = ExecutionContextFactory::test_context();
    let dir = std::env::temp_dir().join(format!("moqui-key-fields-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let screen = dir.join("Lines.xml");
    let list = |name: &str, more: &str| {
        format!(
            r#"<form-list name="{name}" list="lines" transition="save" {more}><field name="lineId"><default-field><hidden/></default-field></field>
            <field name="orderId"><default-field><hidden/></default-field></field><field name="note"><default-field><text-line/></default-field></field></form-list>"#
        )
    };
    std::fs::write(
        &screen,
        format!(
            r#"<screen require-authentication="false"><transition name="save"><default-response url="."/></transition>
            <actions><script>lines = [{{lineId: 'L1', orderId: 'O1', note: 'One'}}]</script></actions><widgets>{}{}{}</widgets></screen>"#,
            list("Named", r#"key-fields="lineId, orderId""#),
            list("Plain", ""),
            r#"<form-list name="Further" extends="Named" list="lines"/>"#
        ),
    )
    .unwrap();
    let render = |mode: &str| {
        make_render(context.factory())
            .root_screen(screen.to_string_lossy().into_owned())
            .screen_path("")
            .render_mode(mode)
            .render()
            .unwrap()
            .body_text()
    };
    let (qvt, tui) = (render("qvt"), render("tui"));
    let table = |name: &str| part_of(&qvt, &format!(r#"id="{name}_table""#), ">").to_string();
    for name in ["Named", "Further"] {
        assert!(
            table(name).contains(r#" data-key-fields="lineId orderId""#),
            "{}",
            table(name)
        );
    }
    assert!(!table("Plain").contains("data-key-fields"), "{}", table("Plain"));
    assert_eq!(tui.matches(r#""keyFields":["lineId","orderId"]"#).count(), 2, "{tui}");
    let _ = std::fs::remove_dir_all(&dir);
}

/// The views of a form-list (style-guide §8.2: `views`, `view-board`, `view-calendar`): an m-list-views around the list with the
/// fields the views read as plain values and their display text, the board's and calendar's settings (the transitions with
/// their parameters and the list's hidden-parameters, the key fields, the colors of color-map), and a card_{index} slot per row
/// written as the list writes the cells, outside the row's form; markdown-view is an m-markdown with its text as an attribute
/// value. html shows the list and the markdown as text.
#[test]
fn form_list_views_and_the_markdown_view() {
    let out = check("views", &[]);
    for expected in [
        r##"<m-markdown id="Notes" text="# Notes {{x}}"##,
        r#"base-path="/apps/wiki" strip-title="Notes" :wiki-links="true" class="q-mt-sm"></m-markdown>"#,
        r#"<m-list-views id="Tasks_views" form-name="Tasks""#,
        r#":views="['board','list','calendar']""#,
        "'groupField':'stage','titleField':'name','sumField':'points'",
        "'keyFields':['taskId']",
        "'transition':'/moveTask','parameters':{'projectId':'P9'}",
        r#"form-location="/#Tasks""#,
        "'colors':{'todo':'info','doing':'warning'}",
        "'createTransition':'/newTask'",
        "'modes':['week','month','day','list']",
        // column-labels with no known columns: the map, which the board's columns of the rows' values take
        // a title with a quote and a backslash is one string literal
        r"'columns':[],'flow':{},'columnLabels':{'todo':'Owner\'s \\ part'}",
        "'columns':[],'flow':{},'columnLabels':{'Ada':'Ada L.'}",
        // range-find: the calendar asks the screen's form request for the rows of the dates it shows
        "'rangeFind':true,'rangeUrl':'/actions/Tasks','listName':'taskList'",
        "<template v-slot:card_0><div class=\"m-card-head row no-wrap\"><div class=\"m-card-title\">",
        "<span class=\"m-card-label m-muted\">Owner</span>",
        "</m-list-views>",
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    // the rows: plain values with the display text where it differs (a status label, the formatted number), no request text compiled
    assert!(out.contains("'stage':'todo','stage_display':'To do'"), "{out}");
    assert!(out.contains("'points':3,'points_display':'3.0'"), "{out}");
    assert!(
        out.contains("class=\"m-link-text\" data-browser-navigation>Write &#123;&#123;spec}}</a>"),
        "{out}"
    );
    // a list without a transition: no moves, its key the title field; a card per row, outside any row form, in the one list
    // that opens at its board: the others open at the list, and their cards are read when the board is picked
    assert!(
        out.contains(r#"<m-list-views id="Plain_views" form-name="Plain""#),
        "{out}"
    );
    assert_eq!(out.matches("<template v-slot:card_").count(), 3, "{out}");
    for (name, shown) in [
        ("Tasks", "board"),
        ("Plain", "list"),
        ("Grouped", "list"),
        ("Outline", "tree"),
    ] {
        let views = part_of(&out, &format!(r#"<m-list-views id="{name}_views""#), ">\n");
        assert!(
            views.contains(&format!(r#"shown="{shown}" rows-url="/" rows-form="{name}""#)),
            "{views}"
        );
    }
    // group-fields: the first the default, a Group by choice of each with its title; all-rows asks the form request for up to
    // max-rows; peek-url: the detail's path and the key field, and a list row says its index
    for expected in [
        "'groupField':'owner'",
        "'groups':[{'field':'owner','label':'owner','columns':[],'flow':{}},{'field':'stage','label':'Stage'}]",
        "'allRows':true,'rowsUrl':'/actions/Grouped','listName':'taskList','maxRows':50",
        r#":peek="{'url':'/open','parameters':{},'keyField':'taskId'}""#,
        r#"<div role="row" class="tr" data-row="0" tabindex="0" aria-selected="true">"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert!(
        out.contains(r#"<div role="row" class="tr" tabindex="0" aria-selected="true"><m-form name="Tasks_0""#),
        "no index without a peek-url: {out}"
    );
    // view-tree: its settings (the columns less the roll-up, the roll-up's title, the transitions), the rows' parent, child count
    // and roll-up, and a tree_{index} slot per row: the row's cells in a form of the row, the first with the tree's lead
    for expected in [
        r#":views="['tree','list']""#,
        "'parentField':'parentId','keyFields':['nodeId'],'childCountField':'kids','rollups':[{'name':'totalPoints','label':'Total points'}]",
        "'columns':[{'fields':['label'],'label':'Item','align':''},{'fields':['points'],'label':'Points','align':'right'}]",
        "'childrenUrl':'/planTask'",
        "'confirmMove':true",
        "'transition':'/moveTask'",
        "{'nodeId':'N2','label':'Sign-in','parentId':'N1','kids':0,'totalPoints':8}",
        r#"<template v-slot:tree_1="mqTree"><m-form name="Outline_t1" id="Outline_t1" action="/open""#,
        r#"<div role="gridcell" class="td"><div class="m-tree-cell row no-wrap items-center"><m-tree-lead :t="mqTree.t"></m-tree-lead><div class="m-tree-label">"#,
        r#"<m-text-line id="Outline_points_t1""#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    let slot = &out[out.find(r#"<template v-slot:tree_0="#).unwrap()..];
    let slot = &slot[..slot.find("</template>").unwrap()];
    assert!(
        !slot.contains("totalPoints_0_display") && !slot.contains("Outline_totalPoints"),
        "the roll-up is no cell of the tree row: {slot}"
    );
    let html = render_mode("views", "", "html", &[]);
    assert!(
        !html.contains("m-list-views") && html.contains("Write {{spec}}"),
        "{html}"
    );
    assert!(
        html.contains(r##"<div id="Notes" class="markdown-view q-mt-sm" style="white-space:pre-wrap"># Notes {{x}}"##),
        "{html}"
    );
    // html: the tree, the view chosen first, is the page's rows under their parents, the first cell indented; the list as it is
    let tree = &html[html.find(r#"id="Outline_table""#).unwrap()..];
    assert!(
        tree.find(">Portal<").unwrap() < tree.find(">Sign-in<").unwrap()
            && tree.contains(r#"<tr data-level="2"><td style="padding-left:24px">"#),
        "{tree}"
    );
    let list = render_mode("views", "", "html", &[("view", "list")]);
    let list = &list[list.find(r#"id="Outline_table""#).unwrap()..];
    assert!(
        list.find(">Sign-in<").unwrap() < list.find(">Portal<").unwrap() && !list.contains("data-level"),
        "{list}"
    );
    let text = render_mode("views", "", "text", &[]);
    assert!(text.contains("See [the spec](spec/One)"), "{text}");
}

/// The lanes of a form-list (`view-lanes`): its settings, the arrows of a row as one list of `{id, label, style}` however they
/// are given, and a `lane_{index}` slot for each row that is a step (it has a key and is no divider). With a false
/// `move-condition` nothing changes there. `view-tree max-level` is the tree's deepest level.
#[test]
fn form_list_lanes_are_the_rows_as_steps_with_their_arrows() {
    let out = check("lanes", &[]);
    let story = part_of(&out, r#"<m-list-views id="Story_views""#, ">\n");
    for expected in [
        r#":views="['lanes','list']""#,
        "'laneField':'actor','titleField':'name','keyFields':['stepId'],'nextField':'next','previousField':'before','dividerField':'period','numberField':'stepId'",
        "'laneOrder':['Buyer','Seller','Bank']",
        "'parameterName':'toActor'",
        "'transition':'/move','parameters':{'storyId':'ST'}",
        "'linkTransition':'/link'",
        "'linkLabelName':'linkName'",
        "'linkScreen':'/add','linkScreenParameters':{'storyId':'ST'}",
        "'createTransition':'/add'",
        "'createTitle':'Add a status'",
        "'laneLabels':{'Bank':'The bank'}",
        "'next':[{'id':'S2'},{'id':'S3','label':'Or','style':'dotted'}]",
        "'next':[{'id':'S3'},{'id':'S1'}]",
        "'before':[{'id':'S1'}]",
        r#"shown="lanes""#,
    ] {
        assert!(story.contains(expected), "{expected} in {story}");
    }
    let steps = part_of(
        &out,
        r#"<m-list-views id="Story_views""#,
        r#"<m-list-views id="Fixed_views""#,
    );
    let slots: Vec<usize> = (0..5)
        .filter(|index| steps.contains(&format!("<template v-slot:lane_{index}>")))
        .collect();
    assert_eq!(slots, [0, 3, 4], "{out}");
    let fixed = part_of(&out, r#"<m-list-views id="Fixed_views""#, ">\n");
    for gone in ["/move", "/link", "/add"] {
        assert!(!fixed.contains(gone), "{gone} in {fixed}");
    }
    let flat = part_of(&out, r#"<m-list-views id="Flat_views""#, ">\n");
    assert!(flat.contains("'maxLevel':1"), "{flat}");
    // a view's rows alone, and html, which shows the list
    let rows = render_path("lanes", "", &[("moquiListRows", "Fixed.lanes")]);
    assert!(
        rows.starts_with(r#"<m-list-view-rows view="lanes""#) && rows.matches("<template v-slot:lane_").count() == 4,
        "{rows}"
    );
    let html = render_mode("lanes", "", "html", &[]);
    assert!(
        html.contains("a row that adds one") && !html.contains("m-list-views"),
        "{html}"
    );
}

/// A request for the rows of one view of a list answers those alone: its values and settings and a slot for each row, with the
/// forms of the rows' links, and nothing else of the page. A view the list does not have, or a form the page does not, is an error.
#[test]
fn the_rows_of_a_view_are_answered_alone() {
    let rows = |asked: &str| render_path("views", "", &[("moquiListRows", asked)]);
    let board = rows("Grouped.board");
    assert!(
        board.starts_with(r#"<m-list-view-rows view="board" :rows="[{'taskId':'T1'"#)
            && board.trim_end().ends_with("</m-list-view-rows>")
            && board.contains(r#":board="{'groupField':'owner'"#),
        "{board}"
    );
    assert_eq!(board.matches("<template v-slot:card_").count(), 3, "{board}");
    for other in ["m-list-views", "m-markdown", "tree_0", r#"role="grid""#] {
        assert!(!board.contains(other), "{other} in {board}");
    }
    let tree = rows("Outline.tree");
    assert_eq!(tree.matches("<template v-slot:tree_").count(), 2, "{tree}");
    assert!(
        tree.starts_with(r#"<m-list-view-rows view="tree""#) && !tree.contains("card_0"),
        "{tree}"
    );
    // the calendar's are the board's cards; the page's view is the one the view parameter names, when the list has it
    let calendar = rows("Tasks.calendar");
    assert_eq!(calendar.matches("<template v-slot:card_").count(), 3, "{calendar}");
    assert_compiles(
        &["board".to_string(), "tree".to_string(), "calendar".to_string()],
        &[board, tree, calendar],
    );
    for (asked, view) in [("Plain.tree", "tree"), ("Nothing.board", "board")] {
        let context = ExecutionContextFactory::test_context();
        let output = make_render(context.factory())
            .root_screen(render_dir().join("views.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode("qvt")
            .parameters(BTreeMap::from([("moquiListRows".to_string(), Value::string(asked))]))
            .render()
            .unwrap_or_else(|err| panic!("{view}: {err}"));
        assert_eq!(output.status, 404, "{asked}: {}", output.body_text());
        assert!(!output.body_text().contains("m-list"), "{}", output.body_text());
    }
}

/// The part of the output from `start` to the first `end` after it.
fn part_of<'a>(out: &'a str, start: &str, end: &str) -> &'a str {
    let from = out.find(start).unwrap_or_else(|| panic!("no {start} in {out}"));
    let rest = &out[from..];
    &rest[..rest.find(end).unwrap_or(rest.len())]
}

/// A row-selection whose condition is false, or fails to evaluate, is written as a list without row-selection (no checkbox set,
/// checkbox column or actions); a view whose move-condition is false has no transition, so its cards and rows do not move. html
/// writes no selection either way.
#[test]
fn a_row_selection_condition_and_a_view_move_condition_turn_them_off() {
    let out = check("gated", &[]);
    assert_eq!(out.matches("<m-checkbox-set").count(), 1, "{out}");
    let on = part_of(&out, "<m-checkbox-set", "</m-checkbox-set>");
    assert!(
        on.contains(r#"checkbox-parameter="taskIds""#) && on.contains(r#"id="SelOn_table""#) && on.contains("Bulk On"),
        "{on}"
    );
    assert!(!on.contains("BulkHidden") && !on.contains("BulkBroken"), "{on}");
    for (name, next) in [("SelOff", "SelBad_table"), ("SelBad", "BoardFixed_views")] {
        let off = part_of(&out, &format!(r#"id="{name}_table""#), next);
        assert!(
            !off.contains("checkbox") && !off.contains("Bulk") && !off.contains(r#"<div class="td">&nbsp;</div>"#),
            "{off}"
        );
        // the rows as a list's with no row-selection: the row's form first
        assert!(
            off.contains(&format!(
                r#"<div role="row" class="tr" tabindex="0" aria-selected="true"><m-form name="{name}_0""#
            )),
            "{off}"
        );
    }
    let fixed = part_of(&out, r#"<m-list-views id="BoardFixed_views""#, ">");
    assert!(fixed.contains("'transition':null,'parameters':null"), "{fixed}");
    let moves = part_of(&out, r#"<m-list-views id="BoardMoves_views""#, ">");
    assert!(moves.contains("'transition':'/moveTask'"), "{moves}");
    let fixed = part_of(&out, r#"<m-list-views id="TreeFixed_views""#, ">");
    assert!(fixed.contains("'transition':null,'parameters':null"), "{fixed}");
    let moves = part_of(&out, r#"<m-list-views id="TreeMoves_views""#, ">");
    assert!(moves.contains("'transition':'/moveTask'"), "{moves}");
    let html = render_mode("gated", "", "html", &[]);
    assert!(
        html.contains("SelOn") && !html.contains("Bulk") && !html.contains("checkbox"),
        "{html}"
    );
}

/// A board by status writes the columns get#ListViewColumns answers: every status of the type of the rows' statuses in sequence
/// order with its label and color, then a value that is no status, and the flow's transitions between them; a calendar colored
/// by a status gets the status colors; column-order with a status asks for its labels too.
#[test]
fn a_status_board_has_the_columns_and_flow_of_the_status_type() {
    let context = status_context();
    let _entered = context.enter();
    let out = make_render(context.factory())
        .root_screen(render_dir().join("views-status.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("qvt")
        .render()
        .unwrap_or_else(|err| panic!("views-status: {err}"))
        .body_text();
    assert_compiles(&["views-status".to_string()], std::slice::from_ref(&out));
    for expected in [
        "'columns':[{'value':'EsNotStarted','label':'Not Started','color':'grey-7'},{'value':'EsRunning','label':'Running','color':'primary'},\
         {'value':'EsComplete','label':'Complete','color':'positive'},{'value':'EsOtherError','label':'Other Error','color':'negative'},\
         {'value':'ZZ_UNKNOWN','label':'ZZ_UNKNOWN','color':''}]",
        "'flow':{'EsComplete':['EsRunning'],'EsNotStarted':['EsRunning'],'EsOtherError':['EsRunning'],'EsRunning':['EsComplete','EsNotStarted','EsOtherError']}",
        "'keyFields':['syncId']",
        "'colors':{'EsNotStarted':'grey-7','EsRunning':'primary','EsComplete':'positive','EsOtherError':'negative'}",
        "'columnOrder':['EsComplete','EsRunning']",
        "'statusId':'EsRunning','statusId_display':'Running'",
        // a status word, which a list cell keeps on its line
        r#"class="m-status""#,
        // status-flow-id: that flow's transitions are the drag hints, not Default's
        "'statusFlowId':'FastSync'",
        "'flow':{'EsNotStarted':['EsComplete']}",
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
}

/// A board's column-labels titles the columns it names over their descriptions, an empty column of column-order too, from a
/// `${}` map, value:title pairs (a `${}` in them expanded) or a `${}` list of pairs; a column it leaves out, or gives an empty
/// title, keeps its description, a value that names an Object member (constructor) is no title, and an expression that fails
/// is logged as an error and leaves every column its description.
#[test]
fn a_boards_column_labels_title_its_columns() {
    let context = status_context();
    let _entered = context.enter();
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let render = || {
        tracing::subscriber::with_default(crate::testing::LogSubscriber(std::sync::Arc::clone(&lines)), || {
            make_render(context.factory())
                .root_screen(render_dir().join("views-status.xml").to_string_lossy().into_owned())
                .screen_path("")
                .render_mode("qvt")
                .render()
                .unwrap_or_else(|err| panic!("views-status: {err}"))
                .body_text()
        })
    };
    // rendered twice and the log read after both: the first error of the logger's callsite can miss this test's subscriber
    // when another test (tui's twin of this one) logs through that callsite at the same moment
    let first = render();
    let out = render();
    assert_eq!(first, out, "the same render twice");
    let logged = lines.lock().unwrap().join("\n");
    assert!(
        logged.contains("The column-labels of the view-board of form-list Failed in screen ")
            && logged.contains("views-status.xml failed, its columns keep their descriptions"),
        "{logged}"
    );
    let members = part_of(&out, r#"<m-list-views id="Members_views""#, ">");
    for expected in [
        "{'value':'constructor','label':'constructor','color':''}",
        "{'value':'toString','label':'Text','color':''}",
        "{'value':'EsRunning','label':'Going','color':'primary'}",
        "'columnLabels':{'toString':'Text','EsRunning':'Going'}",
    ] {
        assert!(members.contains(expected), "{expected} in {members}");
    }
    let labelled = part_of(&out, r#"<m-list-views id="Labelled_views""#, ">");
    for expected in [
        // EsNotStarted has no card: the column-order column is titled too
        "{'value':'EsNotStarted','label':'Draft','color':'grey-7'},{'value':'EsRunning','label':'Released','color':'primary'},\
         {'value':'EsComplete','label':'Complete','color':'positive'}",
        "{'value':'ZZ_UNKNOWN','label':'ZZ_UNKNOWN','color':''}",
        "'columnLabels':{'EsNotStarted':'Draft','EsRunning':'Released'}",
    ] {
        assert!(labelled.contains(expected), "{expected} in {labelled}");
    }
    let paired = part_of(&out, r#"<m-list-views id="Paired_views""#, ">");
    for expected in [
        "{'value':'EsRunning','label':'Going','color':'primary'}",
        "{'value':'EsComplete','label':'Complete','color':'positive'}",
        "{'value':'ZZ_UNKNOWN','label':'Unknown','color':''}",
        "'columnLabels':{'EsRunning':'Going','ZZ_UNKNOWN':'Unknown'}",
    ] {
        assert!(paired.contains(expected), "{expected} in {paired}");
    }
    let failed = part_of(&out, r#"<m-list-views id="Failed_views""#, ">");
    assert!(
        failed.contains("{'value':'EsRunning','label':'Running','color':'primary'}")
            && !failed.contains("columnLabels"),
        "{failed}"
    );
}

/// `scan-input` (style-guide §8.1, WH-SCAN): an m-scan-input over the screen's scanResolve transition with the form and field
/// names, the parameter children (evaluated) and the depends-on fields; its companions seeded in fields-initial. html is a text
/// input posting as name_scanText with the hidden id, type and scan id inputs; tui a drop-down searching scanResolve plus a
/// hidden scan id; text the value.
#[test]
fn a_scan_input_resolves_through_the_screen() {
    let out = check("scan", &[]);
    for expected in [
        r#"<m-scan-input name="assetId" id="Move_assetId" label="Asset" resolve-url="/scanResolve" :resolve-parameters="{'scanForm':'Move','scanField':'assetId','facilityId':'WH1'}" :depends-on="{'locationId':'locationId'}" allowed-types="asset,lot" placeholder="Scan an asset" v-model="formProps.fields.assetId"></m-scan-input>"#,
        r#"allowed-types="location" scan-id-field="countScanId" :auto-submit="false" confirm"#,
        r#"'assetId_type':'','assetId_scanText':'','scanId':''"#,
        r#"'binId_type':'','binId_scanText':'','countScanId':''"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    let html = render_mode("scan", "", "html", &[]);
    for expected in [
        r#"<span class="scan-input" data-scan-url="/scanResolve" data-params="{&quot;scanForm&quot;:&quot;Move&quot;,&quot;scanField&quot;:&quot;assetId&quot;,&quot;facilityId&quot;:&quot;WH1&quot;}""#,
        r#"data-allowed="asset,lot" data-scan-id-field="scanId">"#,
        r#"name="assetId_scanText""#,
        r#"placeholder="Scan an asset""#,
        r#"<input type="hidden" name="assetId" value=""><input type="hidden" name="assetId_type" value=""><input type="hidden" name="scanId" value="">"#,
        r#"data-no-submit data-confirm-scan"#,
        r#"<input type="hidden" name="countScanId" value="">"#,
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    let tui = render_mode("scan", "", "tui", &[]);
    let doc: serde_json::Value = serde_json::from_str(&tui).unwrap_or_else(|err| panic!("{err}: {tui}"));
    let text = doc.to_string();
    assert!(text.contains(r#""optionsUrl":"/scanResolve""#), "{text}");
    assert!(
        text.contains(r#""scanField":"assetId""#) && text.contains(r#""scanForm":"Move""#),
        "{text}"
    );
    assert!(text.contains(r#""facilityId":"WH1""#), "{text}");
    assert!(text.contains(r#""name":"countScanId""#), "{text}");
    let plain = render_mode("scan", "", "text", &[]);
    assert!(!plain.contains("scan-input"), "{plain}");
}

/// `disable-condition` and `disable-message` (ACC-UI-039): an action the user lacks the authority for is shown disabled with
/// its reason, as a tooltip on a focusable note that names it, and does nothing (a container-dialog has no dialog, a link no
/// form); when the condition is false it is as usual. html gives the reason as the title, and tui a disabled link with the
/// reason.
#[test]
fn an_action_disabled_for_a_reason_shows_it_and_does_nothing() {
    let out = check("unavailable", &[]);
    let reason = "Exchange rates are maintained by a finance administrator of every organization";
    assert!(
        out.contains(&format!(
            r#"<span tabindex="0" role="note" aria-label="Add exchange rate: {reason}"><q-btn id="AddRate_button" disabled unelevated no-caps icon="sym_o_add" label="Add exchange rate"></q-btn><q-tooltip>{reason}</q-tooltip></span>"#
        )),
        "{out}"
    );
    assert!(
        !out.contains("the add form") && !out.contains(r#"<m-container-dialog id="AddRate""#),
        "{out}"
    );
    assert!(
        out.contains(r#"<m-container-dialog id="EditRate""#) && out.contains("the edit form"),
        "{out}"
    );
    let import = part_of(&out, r#"aria-label="Import rates: Imports need"#, "</span>");
    assert!(
        import.contains("<q-btn")
            && import.contains(" disabled ")
            && import.contains("<q-tooltip>Imports need a finance"),
        "{import}"
    );
    assert!(
        !out.contains(r#"<m-form name="#) || out.matches("<m-form").count() == 1,
        "only Fetch rates has a form: {out}"
    );
    assert!(!out.contains(r#"aria-label="Fetch rates: "#), "{out}");

    let html = render_mode("unavailable", "", "html", &[]);
    assert!(
        html.contains(&format!(
            r#"disabled data-btn="primary" title="{reason}" aria-label="Add exchange rate: {reason}">"#
        )),
        "{html}"
    );
    assert!(
        !html.contains("the add form") && html.contains("the edit form"),
        "{html}"
    );
    assert!(
        html.contains(r#"aria-disabled="true" title="Imports need a finance administrator of every organization""#),
        "{html}"
    );

    let tui: serde_json::Value = serde_json::from_str(&render_mode("unavailable", "", "tui", &[])).unwrap();
    let text = tui.to_string();
    let walk = |id: &str| -> serde_json::Value {
        fn find(node: &serde_json::Value, id: &str) -> Option<serde_json::Value> {
            if node.get("id").and_then(|v| v.as_str()) == Some(id) {
                return Some(node.clone());
            }
            let kids = node.get("c").or(node.as_array().map(|_| node))?;
            kids.as_array()?.iter().find_map(|kid| find(kid, id))
        }
        find(&tui, id).unwrap_or_else(|| panic!("no {id} in {text}"))
    };
    let add = walk("AddRate");
    assert_eq!(add["t"], "link", "{add}");
    assert_eq!(add["disabled"], true, "{add}");
    assert_eq!(add["reason"], reason, "{add}");
    assert_eq!(walk("EditRate")["t"], "dialog");
    assert!(
        !text.contains("the add form") && text.contains("the edit form"),
        "{text}"
    );
    assert!(
        text.contains(r#""reason":"Imports need a finance administrator of every organization""#),
        "{text}"
    );
    assert!(!text.contains(r#""reason":"Not yours""#), "{text}");
}

/// Two links of a list cell that post to one transition (Up and Down) are each the button of a form of its own, in the qvt and
/// html modes: a button finds its form by the id. A first one that is shown disabled has no form, and leaves the second its own.
#[test]
fn two_links_of_a_cell_to_one_transition_post_what_each_says() {
    for mode in ["qvt", "html"] {
        let out = render_mode("cell-links", "", mode, &[]);
        let tags = |attribute: &str| -> Vec<&str> { out.split('<').filter(|tag| tag.contains(attribute)).collect() };
        for (id, text, to) in [
            ("Order_actions_0_move_2", "Down", "down"),
            ("Order_actions_1_move", "Up", "up"),
            ("Order_actions_1_move_2", "Down", "down"),
        ] {
            let button = tags(&format!(r#" form="{id}""#));
            assert_eq!(button.len(), 1, "{mode}: the button of {id} in {out}");
            assert!(button[0].ends_with(&format!(">{text}")), "{mode} {id}: {}", button[0]);
            let named = tags(&format!(r#" id="{id}""#));
            assert_eq!(named.len(), 1, "{mode}: one element is {id} in {out}");
            let form = part_of(&out, named[0], "</");
            assert!(
                form.contains(&format!(r#"name="to" value="{to}""#)),
                "{mode} {id}: {form}"
            );
        }
        let disabled = tags(r#" id="Order_actions_0_move""#);
        assert_eq!(disabled.len(), 1, "{mode}: {out}");
        assert!(disabled[0].contains("disabled"), "{mode}: {}", disabled[0]);
        // the ids are the same in the next render of the engine
        let ids = |text: &str| -> Vec<String> {
            text.split(" id=\"")
                .skip(1)
                .filter_map(|rest| rest.split('"').next())
                .map(str::to_string)
                .collect()
        };
        assert_eq!(ids(&render_mode("cell-links", "", mode, &[])), ids(&out), "{mode}");
    }
}

/// `link` `recent-auth`: the browser asks for a recent sign-in before it follows a download, or sends the form of a link that
/// posts, in the qvt and html modes. A link to a screen has nothing to ask. A form's, and that of each row of a list, says so
/// by an expression too, which is the row's own; and a list's says it of its files, not of its print.
#[test]
fn a_link_that_needs_a_recent_sign_in_says_so_to_the_browser() {
    let out = check("recent-auth", &[]);
    assert!(
        out.contains(r#"<a href="/fetch?name=a.zip" data-browser-navigation data-recent-auth>"#),
        "{out}"
    );
    assert!(
        part_of(&out, r#"<m-form action="/save""#, ">").ends_with(" recent-auth"),
        "{out}"
    );
    for (form, asks) in [("Asks", true), ("Rows_0", false), ("Rows_1", true)] {
        let open = part_of(&out, &format!(r#"<m-form name="{form}""#), ">");
        assert_eq!(open.contains(" recent-auth"), asks, "{open}");
    }
    let file = part_of(&out, r#"href="/?renderMode=csv"#, ">");
    assert!(file.contains(" data-recent-auth"), "{file}");
    assert_eq!(out.matches("recent-auth").count(), 5, "{out}");

    let html = render_mode("recent-auth", "", "html", &[]);
    let download = part_of(&html, r#"<a href="/fetch?name=a.zip""#, ">");
    assert!(download.contains(" data-recent-auth"), "{html}");
    assert!(
        html.contains(r#"<form method="post" action="/save" data-recent-auth>"#),
        "{html}"
    );
    for (form, asks) in [("Asks", true), ("Rows_0", false), ("Rows_1", true)] {
        let open = part_of(&html, &format!(r#"<form name="{form}""#), ">");
        assert_eq!(open.contains(" data-recent-auth"), asks, "{open}");
    }
    let file = part_of(&html, r#"href="/?renderMode=csv"#, ">");
    assert!(file.contains(" data-recent-auth"), "{file}");
    assert_eq!(html.matches("data-recent-auth").count(), 5, "{html}");
}

/// A qvue-only screen asked for in html under Standard's `/apps` (its menu, a link, a bookmark) opens at the same path
/// under `/qapps`, with its query, where Material renders it; elsewhere an html request is still a 404
/// (plans/ui-review-dev-aide-workspace.md DEVW-UI-002).
#[test]
fn a_qvue_only_screen_asked_for_in_html_under_apps_opens_in_material() {
    let dir = std::env::temp_dir().join(format!("moqui-qvue-handoff-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Root/apps")).unwrap();
    let write = |name: &str, text: &str| std::fs::write(dir.join(name), text).unwrap();
    let only = r#"<screen require-authentication="false" render-modes="qvue,tui"><widgets><render-mode><text type="qvue"><![CDATA[<template><p>only</p></template>]]></text></render-mode></widgets></screen>"#;
    let parent = r#"<screen require-authentication="false"><widgets><subscreens-active/></widgets></screen>"#;
    write("Root.xml", parent);
    write("Root/apps.xml", parent);
    write("Root/apps/Only.xml", only);
    write("Root/Only.xml", only);
    let root = dir.join("Root.xml").to_string_lossy().into_owned();
    let world = super::World::open("");
    let get = |path: &str, query: &[(&str, &str)]| {
        let mut asked = super::request("GET", path);
        for (name, value) in query {
            asked.query.push(((*name).to_string(), (*value).to_string()));
        }
        crate::screen::serve_at(&world.factory, asked, &root)
    };

    let handed = get("/apps/Only", &[("rootId", "site"), ("path", "a b")]);
    assert_eq!(handed.status, 302, "{}", handed.body_text());
    assert_eq!(handed.header("Location"), Some("/qapps/Only?path=a%20b&rootId=site"));
    let elsewhere = get("/Only", &[]);
    assert_eq!(elsewhere.status, 404, "{}", elsewhere.body_text());
    let _ = std::fs::remove_dir_all(&dir);
}

/// F2: a link, a dialog's button and a submit with a `shortcut` carry `data-shortcut` (which the shell's keymap clicks)
/// and show the key in an m-kbd; a dialog takes it as its `shortcut` property; a key that is not one character and one in
/// a list row are left out. html writes the key as the accesskey.
#[test]
fn a_shortcut_marks_its_element_and_shows_its_key() {
    let out = render_mode("keys", "", "qvt", &[]);
    for expected in [
        r#"data-shortcut="h" aria-keyshortcuts="h""#,
        r#"<span class="m-kbd m-shortcut" aria-hidden="true">h</span>"#,
        r#"data-shortcut="R" aria-keyshortcuts="Shift+R""#,
        r#"shortcut="d""#,
        r#"shortcut="l""#,
        r#"data-shortcut="w""#,
        r#"data-shortcut="y""#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    for absent in [r#"data-shortcut="x""#, "ctrl+s", r#"shortcut="x""#] {
        assert!(!out.contains(absent), "{absent} in {out}");
    }
    let html = render_mode("keys", "", "html", &[]);
    // a container-dialog's and a dynamic-dialog's button too
    for expected in [
        r#"accesskey="h""#,
        r#"accesskey="R""#,
        r#"accesskey="w""#,
        r#"accesskey="d""#,
        r#"accesskey="l""#,
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    assert!(!html.contains(r#"accesskey="x""#), "{html}");
}

/// F3 and F7 (plans/archive/MR-Upgrade-Framework.md): a list's rows take a roving tabindex (the first 0, the others -1), the cell
/// of its `row-open-field` is `data-row-open` (Enter on a row follows its link), and a dialog with `keep-open` passes it and
/// its `keep-values` to its component; one without keep-open passes neither.
#[test]
fn a_list_row_takes_the_row_keys_and_a_keep_open_dialog_says_so() {
    let out = render_mode("entry", "", "qvt", &[]);
    for expected in [
        // a grid: its rows and cells by their roles, the row the keys act on aria-selected (round 2)
        r#"<div role="grid" class="table q-table" id="Lines_table""#,
        r#"<div role="row" class="tr" tabindex="0" aria-selected="true">"#,
        r#"<div role="row" class="tr" tabindex="-1" aria-selected="false">"#,
        r#"<div role="rowgroup" class="tbody">"#,
        r#"<m-container-dialog id="AddLineDialog""#,
        r#"keep-open keep-values="partyId, fromDate">"#,
        r#"<m-dynamic-dialog id="QuickAdd""#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    assert_eq!(out.matches(r#"tabindex="0""#).count(), 1, "{out}");
    assert_eq!(
        out.matches("data-row-open").count(),
        2,
        "the Line cell of each row: {out}"
    );
    let open = out.find("data-row-open").unwrap_or_else(|| panic!("{out}"));
    assert!(
        out[open..]
            .find("lineId=L1")
            .is_some_and(|at| at < out[open..].find("partyId=P2").unwrap_or(usize::MAX)),
        "{out}"
    );
    let quick = out.find("<m-dynamic-dialog").unwrap_or_else(|| panic!("{out}"));
    assert!(
        out[quick..]
            .split('>')
            .next()
            .is_some_and(|tag| tag.contains(" keep-open") && !tag.contains("keep-values")),
        "{out}"
    );
    let once = out
        .find(r#"<m-container-dialog id="OnceDialog""#)
        .unwrap_or_else(|| panic!("{out}"));
    assert!(!out[once..].split('>').next().unwrap_or("").contains("keep-"), "{out}");
    assert_compiles(&["entry".to_string()], std::slice::from_ref(&out));
}

/// A form-list's `focus-field` (plans/archive/MR-Upgrade-Framework.md, Round 2): the first row that takes input in the field has it,
/// the first data row's form (Counts) or, when only the add row takes input in it, that row's form (Lines); an add row whose
/// form does not have it comes back to it, or to its first field, after its own save (`refocus-field`).
#[test]
fn a_list_focus_field_goes_to_the_first_row_that_takes_it_and_an_add_row_comes_back_to_it() {
    let out = render_mode("entry-list", "", "qvt", &[]);
    let tag = |id: &str| {
        let at = out
            .find(&format!(r#"<m-form name="{id}""#))
            .unwrap_or_else(|| panic!("{id} in {out}"));
        out[at..].split('>').next().unwrap_or("").to_string()
    };
    assert!(tag("Lines_last").contains(r#"focus-field="productId""#), "{out}");
    assert!(!tag("Lines_last").contains("refocus-field"), "{out}");
    assert!(!tag("Lines_0").contains("focus-field"), "{out}");
    assert!(tag("Counts_0").contains(r#"focus-field="quantity""#), "{out}");
    assert!(!tag("Counts_1").contains("focus-field"), "{out}");
    assert!(tag("Counts_last").contains(r#"refocus-field="quantity""#), "{out}");
    assert_eq!(out.matches(r#" focus-field="#).count(), 2, "{out}");
    // a box with an id is remembered by the screen that holds it: a hash of its location, the same each render
    let memory = |out: &str| {
        let at = out
            .find(r#"<m-container-box id="Notes""#)
            .unwrap_or_else(|| panic!("{out}"));
        let tag = out[at..].split('>').next().unwrap_or("").to_string();
        tag.split("memory-key=\"")
            .nth(1)
            .and_then(|rest| rest.split('"').next())
            .unwrap_or("")
            .to_string()
    };
    assert!(memory(&out).starts_with('s') && memory(&out).len() > 2, "{out}");
    assert_eq!(memory(&out), memory(&render_mode("entry-list", "", "qvt", &[])));
    assert_compiles(&["entry-list".to_string()], std::slice::from_ref(&out));
}

/// F1 (plans/archive/MR-Upgrade-Framework.md): a form-single field that only shows a value (a display, an anchor link) has the box
/// `m-field-ro`, and its widgets `compact-text`, which compact density draws as label and value text in columns; an id
/// field's display is `m-id` (the mono font). A display beside a button, one in a field-row-big and a field with an input
/// keep their boxes, and a box-less widget after a shows-only box is not drawn as text. html draws every display as its
/// label and text already.
#[test]
fn a_field_that_only_shows_a_value_is_marked_for_the_compact_text_form() {
    let out = render_mode("fields-text", "", "qvt", &[]);
    assert_eq!(out.matches(r#"class="q-ma-sm m-field-ro""#).count(), 3, "{out}");
    assert_eq!(out.matches("compact-text").count(), 3, "{out}");
    for expected in [
        r#"<m-display name="orderId" id="OrderHeader_orderId_display" label="Order" label-wrapper compact-text class="String m-id""#,
        r#"<m-display name="grandTotal" id="OrderHeader_grandTotal_display" label="Total" label-wrapper compact-text class="Double""#,
        r#"<m-field label="Placed by" compact-text>"#,
        r#"<m-display name="statusId" id="OrderHeader_statusId_display" label="Status" label-wrapper class="String m-id""#,
        r#"<div class="big-row-item"><m-display name="customerNote" id="OrderHeader_customerNote_display" label="Customer note" label-wrapper class="String""#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    // a field with no box (a hidden and a display) after a shows-only box is not drawn as text: the box's close ends it
    let currency = out
        .find(r#"id="OrderHeader_currencyUomId_display""#)
        .unwrap_or_else(|| panic!("{out}"));
    assert!(
        !out[currency..].split('>').next().unwrap_or("").contains("compact-text"),
        "{out}"
    );
    let note = out.find(r#"name="note""#).unwrap_or_else(|| panic!("{out}"));
    let note_box = out[..note].rfind("<div class=").unwrap_or(0);
    assert!(
        out[note_box..note].starts_with(r#"<div class="q-ma-sm">"#),
        "{}",
        &out[note_box..note]
    );
    let html = render_mode("fields-text", "", "html", &[]);
    assert!(html.contains(r#"<span class="display String">SO100</span>"#), "{html}");
}

/// A record screen that declares `peek` (the compact form its peek pane asks for) renders with it, but no URL built in
/// the render carries it: a form's answer and a link out of the pane open the full screen.
#[test]
fn a_url_built_in_a_peek_render_does_not_carry_peek() {
    let out = render_mode(
        "Peek",
        "/Order",
        "qvt",
        &[("orderId", "O7"), ("peek", "true"), ("lastStandalone", "true")],
    );
    for expected in [
        r#"href="/Order/update?orderId=O7""#,
        r#"href="/Order?orderId=O7""#,
        r#"action="/Order/update""#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    // the screen still reads it
    assert!(out.contains("compact: true"), "{out}");
    assert!(!out.contains("&amp;peek") && !out.contains("?peek"), "{out}");
}

/// `status-chip` (Big-Reviews1 5.1) writes every mode from one element: in qvt the tonal q-chip of its color, dense unless
/// md, the text encoded (braces as references), with its id, icon, tooltip and class; a color that is not a color name is
/// grey-7, so a row's value cannot break out of the class; a filled chip (a record's key) is the q-chip with no tonal class or
/// color; a chip with no text or a false condition writes nothing. html is a span.status-chip with the color in data-color
/// (data-look for a filled one), html-print, text, csv and xml the text alone (csv and xml in the list's cells only), xlsx
/// the text as the cell's value.
#[test]
fn a_status_chip_writes_its_text_and_color_in_every_mode() {
    let out = render_mode("StatusChips", "", "qvt", &[]);
    for expected in [
        r#"<q-chip id="Headline" square class="q-ma-none m-tonal text-primary q-ml-sm" icon="sym_o_rocket_launch">Released<q-tooltip>Since Monday</q-tooltip></q-chip>"#,
        r#"<q-chip id="RecordKey" dense square class="q-ma-none q-mr-sm text-mono">RK-100</q-chip>"#,
        r#"<q-chip dense square class="q-ma-none m-tonal text-negative">Overdue</q-chip>"#,
        r#"<q-chip dense square class="q-ma-none m-tonal text-positive">Approved</q-chip>"#,
        r#"<q-chip dense square class="q-ma-none m-tonal text-grey-7">On &#123;&#123;hold}} &amp; &lt;b&gt;</q-chip>"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    for absent in ["Hidden chip", "onclick", "text-info"] {
        assert!(!out.contains(absent), "{absent} in {out}");
    }
    assert_compiles(&["StatusChips".to_string()], std::slice::from_ref(&out));

    let html = render_mode("StatusChips", "", "html", &[]);
    for expected in [
        r#"<span id="Headline" class="status-chip q-ml-sm" data-color="primary" title="Since Monday">Released</span>"#,
        r#"<span id="RecordKey" class="status-chip q-mr-sm text-mono" data-look="filled">RK-100</span>"#,
        r#"<span class="status-chip" data-color="negative">Overdue</span>"#,
        r#"<span class="status-chip" data-color="positive">Approved</span>"#,
        r#"<span class="status-chip" data-color="grey-7">On {{hold}} &amp; &lt;b&gt;</span>"#,
    ] {
        assert!(html.contains(expected), "{expected} in {html}");
    }
    assert!(!html.contains("Hidden chip") && !html.contains("onclick"), "{html}");
    let print = render_mode("StatusChips", "", "html-print", &[]);
    assert!(
        print.contains(r#"<span class="status-chip">Released</span>"#),
        "{print}"
    );
    assert!(
        print.contains(r#"<span class="status-chip">On {{hold}} &amp; &lt;b&gt;</span>"#)
            || print.contains("On &#123;&#123;hold}} &amp; &lt;b&gt;"),
        "{print}"
    );
    let text = render_mode("StatusChips", "", "text", &[]);
    for expected in ["Released", "RK-100", "Overdue", "Approved", "On {{hold}} & <b>"] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
    assert!(!text.contains("Hidden chip") && !text.contains("positive"), "{text}");
    assert_eq!(
        render_mode("StatusChips", "", "csv", &[]),
        "\u{FEFF}Code,Status\nA,Approved\nB,On {{hold}} & <b>\nC,\n"
    );
    let xml = render_mode("StatusChips", "", "xml", &[]);
    assert!(
        xml.contains(r#"<RowListEntry code="A" statusText="Approved"/>"#),
        "{xml}"
    );
    assert!(!xml.contains("Released"), "{xml}");
    #[cfg(feature = "xlsx")]
    {
        use calamine::{Data, Reader};
        let context = ExecutionContextFactory::test_context();
        let output = make_render(context.factory())
            .root_screen(render_dir().join("StatusChips.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode("xlsx")
            .render()
            .unwrap();
        let mut book = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(output.body)).unwrap();
        let range = book.worksheet_range("RowList").unwrap();
        assert_eq!(range.get_value((1, 1)), Some(&Data::String("Approved".to_string())));
        assert_eq!(
            range.get_value((2, 1)),
            Some(&Data::String("On {{hold}} & <b>".to_string()))
        );
    }
}

/// A `status-chip` of a status reads what it does not say from the StatusItem: its description, and its color by
/// get#StatusColors, the item's statusColor over the framework's guess from its words; a text and a color at the call win,
/// and an id with no StatusItem is its own text in grey-7. The status id is the chip's data-status.
#[test]
fn a_status_chip_of_a_status_reads_its_description_and_color() {
    let context = status_context();
    let _entered = context.enter();
    add_statuses(&context, "EntitySync", &[("ChipQueued", "5", "Queued", "info")], &[]);
    let render = |mode: &str| -> String {
        make_render(context.factory())
            .root_screen(render_dir().join("status-chips.xml").to_string_lossy().into_owned())
            .screen_path("")
            .render_mode(mode)
            .render()
            .unwrap_or_else(|err| panic!("status-chips {mode}: {err}"))
            .body_text()
    };
    let out = render("qvt");
    for expected in [
        r#"<q-chip dense square class="q-ma-none m-tonal text-primary" data-status="EsRunning">Running</q-chip>"#,
        r#"<q-chip dense square class="q-ma-none m-tonal text-info" data-status="ChipQueued">Queued</q-chip>"#,
        r#"<q-chip dense square class="q-ma-none m-tonal text-info" data-status="EsComplete">Synced</q-chip>"#,
        r#"<q-chip dense square class="q-ma-none m-tonal text-grey-7" data-status="NoSuchStatus">NoSuchStatus</q-chip>"#,
    ] {
        assert!(out.contains(expected), "{expected} in {out}");
    }
    let text = render("text");
    for expected in ["Running", "Queued", "Synced", "NoSuchStatus"] {
        assert!(text.contains(expected), "{expected} in {text}");
    }
}

/// Rows for the status tests of Big-Reviews1 5.1 in a status_context: a status, its sequence, its description and its seeded
/// color in a type of the context, and the Default flow's transitions between them.
pub(super) fn add_statuses(
    context: &crate::context::ExecutionContext,
    type_id: &str,
    items: &[(&str, &str, &str, &str)],
    moves: &[(&str, &str, &str)],
) {
    let _authz = context.disable_authz();
    let facade = context.factory().entity().unwrap();
    let create = |entity: &str, fields: &[(&str, &str)]| {
        let mut value = facade.make_value(entity).unwrap();
        for (name, field) in fields {
            if !field.is_empty() {
                value.set(*name, Value::string(*field));
            }
        }
        value.create(&facade).unwrap();
    };
    for (id, sequence, description, color) in items {
        create(
            "moqui.basic.StatusItem",
            &[
                ("statusId", id),
                ("statusTypeId", type_id),
                ("sequenceNum", sequence),
                ("description", description),
                ("statusColor", color),
            ],
        );
    }
    for (from, to, name) in moves {
        create(
            "moqui.basic.StatusFlowTransition",
            &[
                ("statusFlowId", "Default"),
                ("statusId", from),
                ("toStatusId", to),
                ("transitionName", name),
            ],
        );
    }
}

/// The status-bar reads what a status means apart from the color it is shown in (Big-Reviews1 5.1): a cancelled status
/// seeded grey-7 still ended badly, so its transition is the danger one and a cancelled record's bar has no stage done with
/// Cancelled last; a status seeded warning whose words do not wait (Submitted) stays a stage, and one whose words do (On Hold)
/// is off the stages and has not ended badly, even when it is seeded negative.
#[test]
fn a_status_bar_reads_cancelled_and_waiting_apart_from_the_seeded_color() {
    let context = status_context();
    let _entered = context.enter();
    add_statuses(
        &context,
        "EntitySync",
        &[
            ("EsSubmitted", "3", "Submitted", "warning"),
            ("EsOnHold", "3", "On Hold", "negative"),
            ("EsCancelled", "99", "Cancelled", "grey-7"),
        ],
        &[
            ("EsRunning", "EsCancelled", "Cancel"),
            ("EsCancelled", "EsRunning", "Reopen"),
            ("EsRunning", "EsOnHold", "Hold"),
            ("EsOnHold", "EsRunning", "Resume"),
        ],
    );
    let out = make_render(context.factory())
        .root_screen(render_dir().join("status-cancelled.xml").to_string_lossy().into_owned())
        .screen_path("")
        .render_mode("qvt")
        .render()
        .unwrap_or_else(|err| panic!("status-cancelled: {err}"))
        .body_text();
    let bar = |id: &str| -> serde_json::Value {
        let start = out
            .find(&format!("<m-status-bar id=\"{id}\""))
            .unwrap_or_else(|| panic!("{id} in {out}"));
        let rest = &out[start..];
        let at = rest.find(":bar=\"").unwrap() + 6;
        let text = &rest[at..at + rest[at..].find('"').unwrap()];
        serde_json::from_str(&text.replace('\'', "\"").replace("&amp;", "&")).unwrap()
    };
    let states = |value: &serde_json::Value| -> Vec<String> {
        value["stages"]
            .as_array()
            .unwrap()
            .iter()
            .map(|stage| {
                format!(
                    "{}:{}",
                    stage["statusId"].as_str().unwrap(),
                    stage["state"].as_str().unwrap()
                )
            })
            .collect()
    };
    let danger = |value: &serde_json::Value| -> Vec<String> {
        value["transitions"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|tr| tr["isDanger"] == true)
            .map(|tr| tr["toStatusId"].as_str().unwrap().to_string())
            .collect()
    };
    let running = bar("Running");
    assert_eq!(
        states(&running),
        [
            "EsNotStarted:done",
            "EsRunning:current",
            "EsSubmitted:todo",
            "EsComplete:todo"
        ],
        "{out}"
    );
    assert_eq!(danger(&running), ["EsCancelled", "EsOtherError"], "{out}");
    let cancelled = bar("Cancelled");
    assert_eq!(
        states(&cancelled),
        [
            "EsNotStarted:todo",
            "EsRunning:todo",
            "EsSubmitted:todo",
            "EsComplete:todo",
            "EsCancelled:current"
        ],
        "{out}"
    );
    // held, though seeded negative: its words wait, so it is off the stages, shown where its sequence puts it, and Hold is
    // no danger (an order on hold has not ended)
    let held = bar("Held");
    assert_eq!(
        states(&held),
        [
            "EsNotStarted:done",
            "EsRunning:done",
            "EsSubmitted:done",
            "EsOnHold:current",
            "EsComplete:todo"
        ],
        "{out}"
    );
    assert!(danger(&held).is_empty(), "{out}");
}
