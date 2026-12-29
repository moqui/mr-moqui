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
use crate::versions::tests::{fixture_tree, unlisted_component, WORKSPACE};

#[test]
fn each_edit_changes_only_its_value_and_refuses_a_missing_one() {
    let (out, old) = set_cargo(WORKSPACE, "workspace.package", "1.2.3").unwrap();
    assert_eq!(old, "0.1.0");
    assert_eq!(out, WORKSPACE.replace("version = \"0.1.0\"", "version = \"1.2.3\""));
    assert!(
        out.contains("version_check = { version = \"9\" }"),
        "another section's version stays"
    );
    assert!(set_cargo("[package]\nversion.workspace = true\n", "package", "1.0.0").is_err());
    assert!(set_cargo("[package]\nname = \"x\"\n", "package", "1.0.0")
        .unwrap_err()
        .contains("no version"));

    let json = "{\n  \"version\": \"0.1.0\",\n  \"plugins\": {\"x\": {\"version\": \"7\"}}\n}\n";
    let (out, old) = set_json_top(json, "2.0.0").unwrap();
    assert_eq!(
        (out.as_str(), old.as_str()),
        (
            "{\n  \"version\": \"2.0.0\",\n  \"plugins\": {\"x\": {\"version\": \"7\"}}\n}\n",
            "0.1.0"
        )
    );
    let nested_first = "{\"plugins\": {\"x\": {\"version\": \"0.1.0\"}}, \"version\": \"0.1.0\"}";
    assert!(set_json_top(nested_first, "2.0.0")
        .unwrap_err()
        .contains("not the top-level"));

    let xml = "<?xml version=\"1.0\"?>\n<component name=\"a\"\n   version=\"0.1.0\">\n  <depends-on name=\"b\" version=\"0.1.0\"/>\n  <depends-on name=\"c\" version=\"0.1.0\"/>\n  <depends-on name=\"b\"/>\n</component>\n";
    let (out, old) = set_component(xml, "0.2.0").unwrap();
    assert_eq!(old, "0.1.0");
    assert!(
        out.starts_with("<?xml version=\"1.0\"?>\n<component name=\"a\"\n   version=\"0.2.0\">"),
        "{out}"
    );
    let (out, n) = set_depends_on(&out, "b", "0.3.0");
    assert_eq!(n, 1);
    assert!(
        out.contains("<depends-on name=\"b\" version=\"0.3.0\"/>")
            && out.contains("<depends-on name=\"c\" version=\"0.1.0\"/>")
    );
    assert!(set_component("<component name=\"a\"/>", "1.0.0")
        .unwrap_err()
        .contains("no version attribute"));

    let addons = crate::versions::tests::ADDONS;
    let (out, old) = set_addons(addons, "mr-thing", "0.2.0").unwrap();
    assert_eq!(old, "");
    assert_eq!(
        out,
        addons.replace(
            "name=\"mr-thing\" group=\"moqui\" version=\"\"",
            "name=\"mr-thing\" group=\"moqui\" version=\"0.2.0\""
        )
    );
    let (out, _) = set_addons(addons, "mr-other", "0.2.0").unwrap();
    assert!(out.contains("component-name=\"mr-other\" group=\"me\" version=\"0.2.0\""));
    assert!(
        out.contains("<component name=\"in-comment\" version=\"9\"/>"),
        "the comment stays"
    );
    assert!(set_addons(addons, "in-comment", "1.0.0").is_err());
}

#[test]
fn the_lockstep_plan_touches_every_place_and_a_named_component_only_its_own() {
    let root = fixture_tree("set-version");
    let changes = plan(&root, "0.2.0", &[]).unwrap();
    let rels: Vec<&str> = changes.iter().map(|c| c.rel.as_str()).collect();
    assert_eq!(
        rels,
        [
            "Cargo.toml",
            "addons.xml",
            "crates/app/Cargo.toml",
            "crates/app/tauri.conf.json",
            "runtime/components/addon/mr-other/component.xml",
            "runtime/components/addon/mr-thing/component.xml",
        ]
    );
    let thing = changes
        .iter()
        .find(|c| c.rel.ends_with("mr-thing/component.xml"))
        .unwrap();
    assert_eq!(thing.notes, ["depends-on mr-other -> 0.2.0", "version: 0.1.0 -> 0.2.0"]);
    let addons = changes.iter().find(|c| c.rel == "addons.xml").unwrap();
    assert!(addons
        .after
        .contains("name=\"mr-thing\" group=\"moqui\" version=\"0.2.0\""));
    assert!(addons
        .after
        .contains("component-name=\"mr-other\" group=\"me\" version=\"0.2.0\""));
    let summary = describe(&root, &changes);
    assert!(
        summary.contains("== runtime/components/addon/mr-thing\n  runtime/components/addon/mr-thing/component.xml\n"),
        "{summary}"
    );

    let changes = plan(&root, "0.1.1", &["mr-other".to_string()]).unwrap();
    let rels: Vec<&str> = changes.iter().map(|c| c.rel.as_str()).collect();
    assert_eq!(
        rels,
        [
            "addons.xml",
            "runtime/components/addon/mr-other/component.xml",
            "runtime/components/addon/mr-thing/component.xml"
        ]
    );
    assert!(plan(&root, "0.2", &[]).unwrap_err().contains("not a semantic version"));
    assert!(plan(&root, "0.2.0", &["framework".to_string()])
        .unwrap_err()
        .contains("repository of its own"));

    // a prerelease is a version as any other, the mobile app there or not
    let changes = plan(&root, "0.2.0-rc1", &[]).unwrap();
    assert!(changes.iter().any(|c| c.after.contains("version = \"0.2.0-rc1\"")));

    // applied: the files hold the new values (the fixture has no Cargo.lock, so cargo is not run)
    let changes = plan(&root, "0.2.0", &[]).unwrap();
    assert!(apply(&root, &changes).unwrap().is_empty());
    assert_eq!(crate::versions::workspace_version(&root).unwrap(), "0.2.0");
    assert!(
        plan(&root, "0.2.0", &[]).unwrap().is_empty(),
        "a second run changes nothing"
    );
}

#[test]
fn an_add_on_addons_xml_does_not_list_is_not_in_the_release() {
    let root = fixture_tree("set-version-unlisted");
    let plans = unlisted_component(&root);
    crate::testutil::commit(
        &root,
        "A <a@example.com>",
        "nested",
        &[(
            "crates/app/helper/Cargo.toml",
            "[package]\nname = \"helper\"\nversion = \"0.1.0\"\n",
        )],
    );
    let changes = plan(&root, "0.2.0", &[]).unwrap();
    assert!(
        !changes.iter().any(|c| c.path.starts_with(&plans)),
        "neither its version nor its depends-on"
    );
    assert!(changes.iter().any(|c| c.rel == "crates/app/helper/Cargo.toml"));
    // named, it is set
    let changes = plan(&root, "0.2.0", &["mr-plans".to_string()]).unwrap();
    let rels: Vec<&str> = changes.iter().map(|c| c.rel.as_str()).collect();
    assert_eq!(rels, ["runtime/components/addon/mr-plans/component.xml"]);

    // released, its depends-on is behind: the version checks pass all the same, and it is not tagged
    let changes = plan(&root, "0.2.0", &[]).unwrap();
    apply(&root, &changes).unwrap();
    let mut report = crate::report::Report::default();
    crate::versions::audit(&root, &mut report);
    assert!(
        !report.checks.iter().any(|c| c.status == crate::report::Status::Fail),
        "{:#?}",
        report.checks
    );
    let (targets, others) = crate::tag::targets(&root, "0.1.0");
    assert!(targets.is_empty(), "{targets:?}");
    assert!(
        others.contains(&"runtime/components/addon/mr-plans (not in addons.xml)".to_string()),
        "{others:?}"
    );
}
