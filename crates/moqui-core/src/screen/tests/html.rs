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

//! The html mode: the markup each element writes. A fixture screen in `script/testdata/screen/html/render/<name>.xml`
//! is rendered and compared with `<name>.html` beside it. Set `UPDATE_GOLDEN=1` to rewrite the expected files, then
//! read the diff.

use std::collections::BTreeMap;
use std::path::PathBuf;

use moqui_lib::object::Value;

use crate::context::ExecutionContextFactory;
use crate::screen::make_render;

fn render_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/script/testdata/screen/html/render")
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
        .render_mode("html")
        .parameters(map)
        .render()
        .unwrap_or_else(|err| panic!("{name}: {err}"));
    assert_eq!(output.content_type(), Some("text/html;charset=UTF-8"));
    // The session token differs for each render.
    let text = output.body_text();
    let marker = "name=\"moquiSessionToken\" value=\"";
    let mut out = String::new();
    let mut rest = text.as_str();
    while let Some(at) = rest.find(marker) {
        let end = at + marker.len();
        out.push_str(&rest[..end]);
        out.push_str("TOKEN");
        rest = &rest[end..];
        rest = &rest[rest.find('"').unwrap_or(0)..];
    }
    out.push_str(rest);
    out
}

fn check(name: &str, parameters: &[(&str, &str)]) -> String {
    check_path(name, "", name, parameters)
}

fn check_path(name: &str, screen_path: &str, golden: &str, parameters: &[(&str, &str)]) -> String {
    let actual = render_path(name, screen_path, parameters);
    let path = render_dir().join(format!("{golden}.html"));
    if std::env::var_os("UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, &actual).unwrap();
        return actual;
    }
    let expected = std::fs::read_to_string(&path).unwrap_or_else(|_| panic!("missing {}", path.display()));
    assert_eq!(actual, expected, "{name} differs from {}", path.display());
    actual
}

#[test]
fn containers_links_and_labels() {
    check("containers", &[]);
}

#[test]
fn form_single_with_every_field_type() {
    let out = check("fields", &[("_openDialog", "none")]);
    // a dynamic-options transition declared method="get" answers no POST, so moqui-html.js is told to ask with GET; the
    // ac-transition of method any is posted as before
    assert_eq!(out.matches(r#"data-method="get""#).count(), 1, "{out}");
    assert!(out.contains(r#"data-url="/options" data-method="get""#), "{out}");
    // a time-range is two texts of date math sharing a list of the common times
    assert!(
        out.contains(r#"<datalist id="Everything_window_times"><option value="now" label="Now">"#),
        "{out}"
    );
    assert!(
        out.contains(r#"name="windowFrom" id="Everything_window_from" aria-label="From" value="now-24h""#),
        "{out}"
    );
    assert!(
        out.contains(r#"name="thru" id="Everything_window_thru" aria-label="Through" value="now""#),
        "{out}"
    );
}

#[test]
fn form_lists() {
    let out = check("lists", &[]);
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
        let start = out[..label_at].rfind("<a ").unwrap();
        let end = label_at + out[label_at..].find('>').unwrap();
        let link = &out[start..end];
        assert!(link.contains(&format!("orderByField={order}\"")), "{link}");
        assert_eq!(link.contains("aria-current=\"true\""), current, "{link}");
        assert!(link.contains(&format!("title=\"{label}\"")), "{link}");
    }
    // Find Options with find fields and no header-field submit gets a Find submit of its own (Dialog); one that declares a
    // header-field submit keeps its own and gets no second (MultiColumns)
    let find = r#"<button type="submit" data-btn="primary">Find</button>"#;
    let dialog = &out[out.find(r#"id="Dialog_header""#).expect("Dialog's find form")..];
    let dialog = &dialog[..dialog.find("</form>").unwrap()];
    assert!(dialog.contains(find), "{dialog}");
    let multi = &out[out
        .find(r#"id="MultiColumns_header""#)
        .expect("MultiColumns' find form")..];
    let multi = &multi[..multi.find("</form>").unwrap()];
    assert!(!multi.contains(find), "{multi}");
    assert_eq!(multi.matches(r#"type="submit""#).count(), 1, "{multi}");
    // a find field with a header-field submit: that submit alone (FindSubmit); a find field beside a column whose only submit
    // is its row's default-field one: the Find submit, as that is no header-field submit (DefaultSubmit)
    let form_of = |name: &str| {
        let at = out
            .find(&format!(r#"id="{name}_header""#))
            .unwrap_or_else(|| panic!("{name}'s find form"));
        let form = &out[at..];
        form[..form.find("</form>").unwrap()].to_string()
    };
    let declared = form_of("FindSubmit");
    assert!(!declared.contains(find), "{declared}");
    assert_eq!(declared.matches(r#"type="submit""#).count(), 1, "{declared}");
    let row_submit = form_of("DefaultSubmit");
    assert!(row_submit.contains(find), "{row_submit}");
    // the spreadsheet export is an Office Open XML file, named so (PUR-UI-005)
    assert!(out.contains(">XLSX</a>"), "{out}");
    assert!(!out.contains(">XLS<"), "{out}");
    // an unpaginated list whose only tool is an export still has it (COM-UI-006)
    assert!(out.contains("saveFilename=ExportOnly.csv"), "{out}");
}

/// A rich text-area is the cleaned note, not a textarea of the tags. `editor-type="html"` stays a textarea
/// (`html-fields`).
#[test]
fn a_rich_text_area_is_the_note() {
    let html = render_path("rich-text", "", &[]);
    assert!(html.contains("m-rich-text-content"), "{html}");
    assert!(html.contains("<strong>there</strong>"), "{html}");
    assert!(html.contains("data-rich-text"), "{html}");
    assert!(!html.contains("<textarea"), "{html}");
    assert!(!html.contains("<script"), "{html}");
}

#[test]
fn subscreen_menus_tabs_and_panels() {
    // A menu group's caption comes before the first of its run of items, in the tabs and the popup alike: Main above
    // First, More above Second and not again above Third.
    let one = check_path("Menu", "", "menu-one", &[]);
    let caption = |group: &str| format!(r#"<li class="menu-group">{group}</li>"#);
    let tabs = &one[..one.find("<details").unwrap_or(one.len())];
    let at = |text: &str| tabs.find(text).unwrap_or_else(|| panic!("no {text} in {tabs}"));
    assert!(at(&caption("Main")) < at("First Tab"), "{tabs}");
    assert!(
        at("First Tab") < at(&caption("More")) && at(&caption("More")) < at("Second Tab"),
        "{tabs}"
    );
    assert_eq!(one.matches(&caption("More")).count(), 2, "{one}");
    check_path("Menu", "/Two", "menu-two", &[]);
    check_path("Panel", "", "panel-one", &[]);
    check_path("Panel", "/Two", "panel-two", &[("lastStandalone", "0")]);
}
