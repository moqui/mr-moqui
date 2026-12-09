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

/// A shortcut that never acts is a finding: not one character, a key the clients keep, in a list row, or the second of
/// a key in its scope. One per scope (the screen, a dialog, a button menu) is fine.
#[test]
fn a_shortcut_that_never_acts_is_reported() {
    let text = r#"<screen><widgets>
    <link url="hold" text="Hold" shortcut="h"/>
    <link url="release" text="Release" shortcut="r"/>
    <link url="again" text="Again" shortcut="h"/>
    <link url="next" text="Next" shortcut="j"/>
    <link url="save" text="Save" shortcut="ctrl+s"/>
    <container-dialog id="EditDialog" button-text="Edit" shortcut="d">
        <form-single name="Edit" transition="update">
            <field name="submitButton"><default-field><submit text="Save" shortcut="h"/></default-field></field>
        </form-single>
    </container-dialog>
    <button-menu text="More"><link url="clone" text="Clone" shortcut="h"/></button-menu>
    <form-list name="Rows" list="rows">
        <field name="go"><default-field><link url="go" text="Go" shortcut="x"/></default-field></field>
    </form-list>
</widgets></screen>"#;
    let file = crate::screen_lint::lint_screen_text(std::path::Path::new("Keys.xml"), text)
        .unwrap()
        .unwrap();
    let found: Vec<(u32, &str)> = file
        .shortcut_findings
        .iter()
        .map(|(line, detail)| (*line, detail.as_str()))
        .collect();
    let lines: Vec<u32> = found.iter().map(|(line, _)| *line).collect();
    assert_eq!(lines, [4, 5, 6, 14], "{found:?}");
    assert!(found[0].1.contains("line 2 has the key"), "{found:?}");
    assert!(found[1].1.contains("the clients keep"), "{found:?}");
    assert!(found[2].1.contains("one character"), "{found:?}");
    assert!(found[3].1.contains("form-list row"), "{found:?}");
}

/// A status-bar's keys (shortcuts) are checked as shortcuts in the screen's scope, each pair on its own.
#[test]
fn a_status_bars_key_that_never_acts_is_reported() {
    let text = r#"<screen><widgets>
    <link url="hold" text="Hold" shortcut="h"/>
    <status-bar status-id="${statusId}" transition="setStatus"
        shortcuts="OrderApproved:a, OrderHeld:h, OrderSent:g, OrderDone:F, :z, OrderLost"/>
</widgets></screen>"#;
    let file = crate::screen_lint::lint_screen_text(std::path::Path::new("Status.xml"), text)
        .unwrap()
        .unwrap();
    let found: Vec<&str> = file
        .shortcut_findings
        .iter()
        .map(|(_, detail)| detail.as_str())
        .collect();
    assert_eq!(found.len(), 4, "{found:?}");
    assert!(
        found[0].contains("status-bar OrderHeld") && found[0].contains("line 2 has the key"),
        "{found:?}"
    );
    assert!(
        found[1].contains("status-bar OrderSent") && found[1].contains("the clients keep"),
        "{found:?}"
    );
    assert!(found[2].contains("with no status"), "{found:?}");
    assert!(found[3].contains("OrderLost has no key"), "{found:?}");
}
