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
use crate::testutil::{commit, init_repo, scratch, sh_git};

pub const WORKSPACE: &str = "[workspace]\nmembers = []\n\n[workspace.package]\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace.dependencies]\nversion_check = { version = \"9\" }\n";
pub const ADDONS: &str = r#"<addons>
    <!-- Names like <component name="in-comment" version="9"/> in a comment
         are not components -->
    <component name="mr-thing" group="moqui" version="" branch="master"/>
    <component name="my-fork" component-name="mr-other" group="me" version="0.1.0" branch="master"/>
</addons>
"#;

/// A tree with a workspace, a pinned app crate, a tauri.conf.json, a base component, two add-on components in
/// repositories of their own (one depending on the other) and addons.xml.
pub fn fixture_tree(name: &str) -> std::path::PathBuf {
    let root = scratch(name);
    init_repo(&root);
    let thing = root.join("runtime/components/addon/mr-thing");
    let other = root.join("runtime/components/addon/mr-other");
    commit(
        &root,
        "A <a@example.com>",
        "tree",
        &[
            ("Cargo.toml", WORKSPACE),
            ("crates/app/Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\n\n[dependencies]\nx = { version = \"1\" }\n"),
            ("crates/lib/Cargo.toml", "[package]\nname = \"lib\"\nversion.workspace = true\n"),
            ("crates/app/tauri.conf.json", "{\n  \"productName\": \"App\",\n  \"version\": \"0.1.0\",\n  \"plugins\": {\"x\": {\"version\": \"7\"}}\n}\n"),
            (
                "runtime/components/base/framework/component.xml",
                "<?xml version=\"1.0\"?>\n<component name=\"framework\" version=\"${moqui_version}\"/>\n",
            ),
            ("addons.xml", ADDONS),
            (".gitignore", "/runtime/components/addon/*\n"),
        ],
    );
    init_repo(&thing);
    commit(
        &thing,
        "A <a@example.com>",
        "thing",
        &[(
            "component.xml",
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<component xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\"\n        name=\"mr-thing\" version=\"0.1.0\">\n    <depends-on name=\"mr-other\" version=\"0.1.0\"/>\n    <depends-on name=\"framework\"/>\n</component>\n",
        )],
    );
    init_repo(&other);
    commit(
        &other,
        "A <a@example.com>",
        "other",
        &[
            ("component.xml", "<component name=\"mr-other\" version=\"0.1.0\"/>\n"),
            (
                "ReleaseNotes.md",
                "# Notes\n\n## Release 0.1.0 - 1 Jan 2027\n\nFirst.\n\n### Fixes\n\nOne.\n\n## Release 0.0.9\n\nOld.\n",
            ),
        ],
    );
    root
}

/// Adds mr-plans to the tree, an add-on in a repository of its own that addons.xml does not list, depending on
/// mr-other.
pub fn unlisted_component(root: &Path) -> std::path::PathBuf {
    let plans = root.join("runtime/components/addon/mr-plans");
    std::fs::create_dir_all(&plans).unwrap();
    init_repo(&plans);
    commit(
        &plans,
        "A <a@example.com>",
        "plans",
        &[(
            "component.xml",
            "<component name=\"mr-plans\" version=\"0.1.0\">\n    <depends-on name=\"mr-other\" version=\"0.1.0\"/>\n</component>\n",
        )],
    );
    plans
}

#[test]
fn versions_are_read_from_each_place() {
    let root = fixture_tree("versions-read");
    assert_eq!(workspace_version(&root).unwrap(), "0.1.0");
    assert_eq!(cargo_version(WORKSPACE, "workspace.dependencies"), None);
    let pinned: Vec<String> = pinned_crates(&root)
        .iter()
        .map(|p| format!("{}={}", p.file, p.version))
        .collect();
    assert_eq!(pinned, ["crates/app/Cargo.toml=0.1.0"]);
    assert_eq!(tauri_confs(&root)[0].version, "0.1.0");
    let (components, errors) = components(&root);
    assert!(errors.is_empty(), "{errors:?}");
    let names: Vec<(&str, bool)> = components.iter().map(|c| (c.name.as_str(), c.own_repo)).collect();
    assert_eq!(names, [("framework", false), ("mr-other", true), ("mr-thing", true)]);
    assert_eq!(
        components[2].depends,
        [
            ("mr-other".to_string(), Some("0.1.0".to_string())),
            ("framework".to_string(), None)
        ]
    );
    let entries = addons(ADDONS);
    assert_eq!(entries.len(), 2, "the commented one is left out");
    assert_eq!(entries[0].version.as_deref(), Some(""));
    assert_eq!(entries[1].component(), "mr-other");
    assert_eq!(entries[1].line, 5);
}

#[test]
fn release_notes_sections_end_at_the_next_heading_of_their_level() {
    let root = fixture_tree("versions-notes");
    let other = root.join("runtime/components/addon/mr-other");
    assert_eq!(release_notes_have(&other, "0.1.0"), Some(true));
    assert_eq!(release_notes_have(&other, "0.2.0"), Some(false));
    assert_eq!(release_notes_have(&root, "0.1.0"), None);
    let text = std::fs::read_to_string(other.join("ReleaseNotes.md")).unwrap();
    assert_eq!(
        release_notes_section(&text, "0.1.0").unwrap(),
        "First.\n\n### Fixes\n\nOne."
    );
}

#[test]
fn the_git_heads_version_is_after_its_candidates_and_before_the_next_release() {
    let root = fixture_tree("versions-head");
    let status = |version: &str| against_last_tag(&root, &parse(version).unwrap()).0;
    sh_git(&root, &["tag", "v0.1.0-rc3"]);
    assert_eq!(status("0.1.0-head"), Status::Pass);
    assert_eq!(status("0.1.0-rc2"), Status::Fail);
    sh_git(&root, &["tag", "v0.1.0"]);
    assert_eq!(
        status("0.1.0-head"),
        Status::Warn,
        "0.1.0 is released: the head leads up to a later one"
    );
    assert_eq!(status("0.1.1-head"), Status::Pass);
    sh_git(&root, &["tag", "v0.2.0"]);
    assert_eq!(status("0.1.1-head"), Status::Fail);
}

#[test]
fn the_audit_fails_an_empty_addons_version_and_a_wrong_depends_on() {
    let root = fixture_tree("versions-audit");
    let mut report = Report::default();
    audit(&root, &mut report);
    let failed: Vec<&str> = report
        .checks
        .iter()
        .filter(|c| c.status == Status::Fail)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(failed, ["addons.xml mr-thing"], "{:#?}", report.checks);

    // a dependency on a version that is not the other's, and a tag past the version
    let thing = root.join("runtime/components/addon/mr-thing");
    let xml = std::fs::read_to_string(thing.join("component.xml")).unwrap();
    std::fs::write(
        thing.join("component.xml"),
        xml.replace(
            "name=\"mr-other\" version=\"0.1.0\"",
            "name=\"mr-other\" version=\"0.0.1\"",
        ),
    )
    .unwrap();
    sh_git(&root, &["tag", "v0.2.0"]);
    let mut report = Report::default();
    audit(&root, &mut report);
    let failed: Vec<&str> = report
        .checks
        .iter()
        .filter(|c| c.status == Status::Fail)
        .map(|c| c.name.as_str())
        .collect();
    assert_eq!(
        failed,
        [
            "framework version",
            "addons.xml mr-thing",
            "mr-thing depends-on mr-other"
        ],
        "{:#?}",
        report.checks
    );
}
