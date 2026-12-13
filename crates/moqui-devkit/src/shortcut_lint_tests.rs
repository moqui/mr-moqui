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

/// Round 2 (plans/archive/MR-Upgrade-Framework.md): a screen's key that a screen above it on the same page has (its directory's
/// screen, or one that names it in a subscreens-item) is reported on the screen below; a sibling's same key, a dialog's
/// and a key no screen above has are not.
#[test]
fn a_key_a_screen_above_on_the_page_has_is_reported_across_files() {
    let dir = std::env::temp_dir().join(format!("moqui-keys-across-{}", std::process::id()));
    let screen = dir.join("app/screen");
    std::fs::create_dir_all(screen.join("App/Order")).unwrap();
    let write = |path: &str, text: &str| std::fs::write(screen.join(path), text).unwrap();
    write(
        "App.xml",
        r#"<screen><subscreens><subscreens-item name="Shared" location="component://app/screen/Shared.xml"/></subscreens>
<widgets><link url="home" text="Home" shortcut="m"/><subscreens-active/></widgets></screen>"#,
    );
    write(
        "App/Order.xml",
        r#"<screen><widgets>
    <link url="hold" text="Hold" shortcut="h"/>
    <container-dialog id="EditDialog" button-text="Edit" shortcut="d"><label text="x"/></container-dialog>
    <subscreens-panel id="OrderTabs" type="tab"/>
</widgets></screen>"#,
    );
    write(
        "App/Order/Items.xml",
        r#"<screen><widgets>
    <link url="again" text="Hold again" shortcut="h"/>
    <link url="add" text="Add" shortcut="a"/>
    <link url="home" text="Home" shortcut="m"/>
</widgets></screen>"#,
    );
    write(
        "App/Order/Notes.xml",
        r#"<screen><widgets><link url="add" text="Add note" shortcut="a"/></widgets></screen>"#,
    );
    write(
        "Shared.xml",
        r#"<screen><widgets><link url="x" text="Mine" shortcut="m"/></widgets></screen>"#,
    );
    // drawn alone: its own keys only; and a screen whose parent draws no subscreens (a dialog's screen) is alone too
    write(
        "App/Order/Print.xml",
        r#"<screen standalone="true"><widgets><link url="p" text="Hold print" shortcut="h"/></widgets></screen>"#,
    );
    std::fs::create_dir_all(screen.join("App/Dialogs")).unwrap();
    write(
        "App/Dialogs.xml",
        r#"<screen><widgets><link url="d" text="Dialogs" shortcut="q"/></widgets></screen>"#,
    );
    write(
        "App/Dialogs/Pick.xml",
        r#"<screen><widgets><link url="q" text="Quick" shortcut="q"/></widgets></screen>"#,
    );
    let report = crate::screen_lint::lint_screens(std::slice::from_ref(&screen)).unwrap();
    let _ = std::fs::remove_dir_all(&dir);
    let found: Vec<(String, u32, String)> = report
        .files
        .iter()
        .flat_map(|file| {
            let name = file.path.strip_prefix(&screen).unwrap().display().to_string();
            file.shortcut_findings
                .iter()
                .map(move |(line, detail)| (name.clone(), *line, detail.clone()))
        })
        .collect();
    let places: Vec<(&str, u32)> = found.iter().map(|(name, line, _)| (name.as_str(), *line)).collect();
    assert_eq!(
        places,
        [
            ("App/Order/Items.xml", 2),
            ("App/Order/Items.xml", 4),
            ("Shared.xml", 1)
        ],
        "{found:?}"
    );
    assert!(found[0].2.contains("Order.xml line 2"), "{found:?}");
    assert!(found[1].2.contains("App.xml line 2"), "{found:?}");
}
