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

use super::*;

const LISTS: &str = r##"<screen>
    <widgets>
        <form-list name="Plain" list="rows"><field name="a"><default-field><display/></default-field></field></form-list>
        <form-list name="Posted" list="rows" transition="save" header-dialog="false">
            <field name="a"><header-field><drop-down><option key="x"/></drop-down></header-field><default-field><display/></default-field></field>
            <field name="amount"><default-field><display format="#,##0.00"/></default-field></field>
            <field name="total" align="right"><default-field><display currency-unit-field="uom"/></default-field></field>
        </form-list>
        <form-list name="Finds" list="rows" skip-form="true">
            <field name="a"><header-field><text-find/></header-field></field>
            <field name="kind"><header-field><drop-down allow-empty="true" allow-multiple="false"><option key="x"/></drop-down></header-field></field>
            <field name="many"><header-field><drop-down allow-multiple="true"><option key="x"/></drop-down></header-field></field>
        </form-list>
        <form-single name="Pick">
            <field name="p"><default-field><drop-down allow-empty="false"><dynamic-options transition="a"/></drop-down></default-field></field>
            <field name="q"><default-field><drop-down><dynamic-options transition="a" server-search="true"/></drop-down></default-field></field>
            <field name="r"><default-field><drop-down><dynamic-options transition="a" server-search="true" min-length="1"/></drop-down></default-field></field>
            <field name="s"><default-field><drop-down><dynamic-options transition="a" server-search="${on}"/></drop-down></default-field></field>
        </form-single>
    </widgets>
</screen>"##;

/// A list that extends another in another file takes its transition and its find fields.
const EXTENDING: &str = r#"<screen>
    <widgets>
        <form-list name="More" list="rows" extends="component://demo/screen/Lists.xml#Posted"><field name="b"><default-field><display/></default-field></field></form-list>
        <form-list name="Local" list="rows" extends="More"/>
    </widgets>
</screen>"#;

fn tree() -> PathBuf {
    let dir = std::env::temp_dir().join(format!("moqui-form-defaults-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("demo/screen")).unwrap();
    std::fs::write(dir.join("demo/component.xml"), r#"<component name="demo"/>"#).unwrap();
    std::fs::write(dir.join("demo/screen/Lists.xml"), LISTS).unwrap();
    std::fs::write(dir.join("demo/screen/Extending.xml"), EXTENDING).unwrap();
    dir
}

#[test]
fn the_report_lists_each_site_whose_answer_differs_with_what_a_list_extends() {
    let dir = tree();
    let report = report_defaults(std::slice::from_ref(&dir)).unwrap();
    let sites: Vec<(String, u32, &str, &str, &str)> = report
        .sites
        .iter()
        .map(|site| {
            let file = site.path.file_name().unwrap().to_string_lossy().to_string();
            (file, site.line, site.attribute, site.old.as_str(), site.new.as_str())
        })
        .collect();
    assert_eq!(
        sites,
        [
            // the extending lists take Posted's transition (no skip-form site) and its find field (header-dialog
            // false is written there, so neither differs)
            ("Lists.xml".to_string(), 3, "form-list@skip-form", "false", "true"),
            ("Lists.xml".to_string(), 5, "drop-down@allow-empty", "false", "true"),
            ("Lists.xml".to_string(), 6, "field@align", "left", "right"),
            ("Lists.xml".to_string(), 9, "form-list@header-dialog", "false", "true"),
            (
                "Lists.xml".to_string(),
                15,
                "dynamic-options@server-search",
                "false",
                "true"
            ),
            ("Lists.xml".to_string(), 16, "dynamic-options@min-length", "1", "0"),
        ]
    );
    let text = report.render(&dir);
    assert!(
        text.contains("demo/screen/Lists.xml:3\tform-list@skip-form\tfalse\ttrue"),
        "{text}"
    );
    assert!(text.contains("# field@align: 1"), "{text}");
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Only a value equal to the default under both answers is listed: Posted's `header-dialog="false"` and the
/// `min-length="1"` are the old defaults, which keep the old answers once the new ones are on.
#[test]
fn a_written_value_equal_to_the_default_under_both_answers_is_listed() {
    let root = MNode::parse_text("Lists.xml", LISTS).unwrap();
    let written: Vec<String> = written_defaults(&root)
        .into_iter()
        .map(|(line, detail)| format!("{line} {detail}"))
        .collect();
    assert_eq!(written, ["15 drop-down@allow-empty=\"false\""]);
}

#[test]
fn skip_form_with_a_transition_or_multi_is_a_contradiction_and_a_conditional_number_a_site_to_read() {
    let root = MNode::parse_text(
        "Odd.xml",
        r##"<screen><widgets>
        <form-list name="Posted" list="rows" transition="save" skip-form="true" multi="true"/>
        <form-list name="Shown" list="rows" skip-form="true">
            <field name="hours"><conditional-field condition="a"><display format="#,##0.00"/></conditional-field>
                <default-field><display/></default-field></field>
        </form-list>
    </widgets></screen>"##,
    )
    .unwrap();
    let found: Vec<u32> = contradictions(&root).into_iter().map(|(line, _)| line).collect();
    assert_eq!(found, [2, 2]);
    assert_eq!(conditional_numbers(&root), [4]);
}

#[test]
fn a_hand_written_search_picker_with_no_min_length_is_a_site() {
    let text = "<template>\n<m-drop-down v-model=\"a\" server-search\n    :options-url=\"url('x')\"></m-drop-down>\n\
        <m-drop-down server-search :server-min-length=\"0\" label=\"a > b\"></m-drop-down>\n<m-drop-down :options=\"[]\"/>\n</template>";
    assert_eq!(qvue_pickers(text), [2]);
}
