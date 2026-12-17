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

//! The form defaults Big-Reviews1 4.3 changes ([`moqui_lib::form_defaults`]), one fixture screen with each left unset
//! (`testdata/Render/Render/FormDefaults.xml`), rendered in each mode under the old answers and the new
//! ([`crate::screen::defaults::with_v2`]). No app screen is rendered.

use std::collections::BTreeMap;

use moqui_lib::object::Value;

use crate::context::ExecutionContextFactory;
use crate::screen::defaults::with_v2;
use crate::screen::make_render;

fn render_root() -> String {
    format!("{}/src/screen/testdata/Render/Render.xml", env!("CARGO_MANIFEST_DIR"))
}

/// The output of `path` in `mode` under the answers `v2`, on a factory of its own: what a render generates is kept with
/// the screen's definition.
fn render(path: &str, mode: &str, v2: bool) -> String {
    with_v2(v2, || {
        let context = ExecutionContextFactory::test_context();
        let parameters: BTreeMap<String, Value> = [("lastStandalone".to_string(), Value::string("true"))].into();
        make_render(context.factory())
            .root_screen(render_root())
            .screen_path(path)
            .render_mode(mode)
            .parameters(parameters)
            .render()
            .unwrap_or_else(|err| panic!("{path} {mode}: {err}"))
            .body_text()
    })
}

/// Each of `marks` is in the output of the old answers and not the new, or (`false`) the other way round.
fn differs(old: &str, new: &str, marks: &[(&str, bool)]) {
    for (mark, in_old) in marks {
        let (has, lacks) = if *in_old { (old, new) } else { (new, old) };
        assert!(has.contains(mark), "{mark} is missing: {has}");
        assert!(!lacks.contains(mark), "{mark} is there: {lacks}");
    }
}

/// The qvt and html renderers: a list with no transition has no row form, find fields go to a dialog, a find
/// drop-down may be empty, a number column is aligned right, and dynamic options search on the server from no letters.
#[test]
fn each_form_default_renders_its_old_and_new_answer_in_qvt_and_html() {
    let (old, new) = (
        render("/FormDefaults", "qvt", false),
        render("/FormDefaults", "qvt", true),
    );
    differs(
        &old,
        &new,
        &[
            (r#"<m-form name="Plain_0""#, true),
            (r#"<m-container-dialog id="Finds_hdialog""#, false),
            (
                r#"<m-drop-down name="status" id="Finds_header_status" label="Status" form="Finds_header" allow-empty"#,
                false,
            ),
            (r#":options="[{'value':'K1','label':'Kind One'}"#, true),
            (r#"server-search :server-min-length="0""#, false),
            ("text-right", false),
        ],
    );
    // one rule for a column and its widgets: a number in a conditional-field only does not make a number column
    let hours = new
        .split(r#"<m-display name="hours""#)
        .nth(1)
        .and_then(|rest| rest.split('>').next())
        .unwrap();
    assert!(!hours.contains("text-right"), "{hours}");
    let (old, new) = (
        render("/FormDefaults", "html", false),
        render("/FormDefaults", "html", true),
    );
    differs(
        &old,
        &new,
        &[
            (r#"<form name="Plain_0""#, true),
            (r#"<dialog id="Finds_hdialog""#, false),
            (
                r#"<select name="status" id="Finds_header_status" form="Finds_header"><option value=""></option>"#,
                false,
            ),
            (r#"data-search data-url="/FormDefaults/kinds" data-min="0""#, false),
            (
                r#"<div data-align="right"><span class="display Double">1,234.50"#,
                false,
            ),
        ],
    );
}

/// The server-static template binds the same answers, the terminal takes them where it reads the attribute (it has
/// no row form without a transition and aligns a number column right under either), and the text mode aligns the
/// column right.
#[test]
fn each_form_default_renders_its_old_and_new_answer_in_static_tui_and_text() {
    let words = |text: String| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let (old, new) = (
        words(render("/FormDefaultsStatic", "qvt", false)),
        words(render("/FormDefaultsStatic", "qvt", true)),
    );
    // a list with no find fields gets no Find Options dialog though header-dialog is unset (A1-5)
    assert!(!new.contains("Plain_hdialog"), "{new}");
    differs(
        &old,
        &new,
        &[
            ("name: 'Plain_'+_ctx.rowIndex", true),
            ("Finds_hdialog", false),
            (r#"name: "status", form: "Finds_header", "allow-empty": "","#, false),
            (r#""server-search": """#, false),
            (r#""server-min-length": 0"#, false),
            ("text-right", false),
        ],
    );
    let (old, new) = (
        render("/FormDefaults", "tui", false),
        render("/FormDefaults", "tui", true),
    );
    differs(
        &old,
        &new,
        &[
            (r#""title":"Status","w":{"allowEmpty":true"#, false),
            (
                r#""minLength":0,"options":[],"optionsUrl":"/FormDefaults/kinds","serverSearch":true"#,
                false,
            ),
        ],
    );
    assert!(
        old.contains(r#""align":"right""#) && new.contains(r#""align":"right""#),
        "{new}"
    );
    let (old, new) = (
        render("/FormDefaults", "text", false),
        render("/FormDefaults", "text", true),
    );
    differs(&old, &new, &[("|1,234.50", true), ("    1,234.50", false)]);
}

/// The browser keeps a copy of the switch (WebrootVue.qvt.js), for what opening a server-search picker chooses (4.4).
#[test]
fn the_browser_client_has_the_form_defaults_in_force() {
    let client = std::fs::read_to_string(format!(
        "{}/../../runtime/components/base/webroot/screen/webroot/js/WebrootVue.qvt.js",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let copy = format!("qvt.formDefaultsV2 = {};", moqui_lib::form_defaults::FORM_DEFAULTS_V2);
    assert!(client.contains(&copy), "WebrootVue.qvt.js has no {copy}");
}

/// The xlsx and html-print modes take a number column's alignment from the same rule.
#[test]
fn a_number_column_is_aligned_right_in_xlsx_and_print() {
    let xml = std::fs::read_to_string(format!(
        "{}/src/screen/testdata/Render/Render/FormDefaults.xml",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    let generate =
        |mode: &str, v2: bool| with_v2(v2, || crate::screen::generate::generate_xml(mode, &xml, false).unwrap());
    let (old, new) = (generate("xlsx", false), generate("xlsx", true));
    differs(
        &old,
        &new,
        &[
            (r##"["#,##0.00"], true, false);"##, true),
            (r##"["#,##0.00"], true, true);"##, false),
        ],
    );
    let (old, new) = (generate("html-print", false), generate("html-print", true));
    let amount = |align: &str| format!("\"name\": \"amount\",\n        \"align\": \"{align}\",");
    differs(&old, &new, &[(&amount(""), true), (&amount("right"), false)]);
}
