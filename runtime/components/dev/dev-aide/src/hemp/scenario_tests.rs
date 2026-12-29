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

//! The High Level Test Scenarios on texts (plans/archive/Dev-HEMP.md §7.5, §3.4): a scenario made from a story, and
//! Save as spec writing the scenario's link and the spec's tags in one change set. The tags of these fixtures are built
//! from
//! `TAG`, so that the index's line scan of this file does not read them as Dev AIDE's own.

use super::*;
use crate::workspace::sha256;

const TAG: &str = concat!("hemp", ":");

fn steps() -> Vec<NewStep> {
    vec![
        NewStep {
            id: "c1aaa".into(),
            text: "Customer places an order.".into(),
            activity: "story/Fulfil#a1fff".into(),
        },
        NewStep {
            id: "c2aaa".into(),
            text: "Packer packs the shipment.".into(),
            activity: "story/Fulfil#a2fff".into(),
        },
    ]
}

#[test]
fn a_scenario_has_a_step_testing_each_activity_in_order() {
    let text = new_scenario_text("story/Fulfil", "Fulfil Order", &steps()).unwrap();
    assert!(
        text.contains(
            r#"<test-scenario story="story/Fulfil" title="Fulfil Order" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <step id="c1aaa">
        <text>Customer places an order.</text>
        <link type="tests" ref="story/Fulfil#a1fff"/>
    </step>
    <step id="c2aaa">
        <text>Packer packs the shipment.</text>
        <link type="tests" ref="story/Fulfil#a2fff"/>
    </step>
</test-scenario>"#
        ),
        "{text}"
    );
    // a step added below the first, moved, and edited, as a process outline's are
    let text = add_step_text(&text, "c3aaa", "Clerk checks the address.", "", Some("c1aaa")).unwrap();
    assert!(add_step_text(&text, "c4aaa", " ", "", None).is_err());
    let text = move_item_text(&SCENARIO, &text, "c3aaa", "down").unwrap();
    let ids: Vec<String> = outline_of(&text)
        .unwrap()
        .children
        .iter()
        .filter_map(|node| node.attr("id").map(str::to_string))
        .collect();
    assert_eq!(ids, ["c1aaa", "c2aaa", "c3aaa"]);
    let text = update_item_text(&SCENARIO, &text, "c3aaa", Some("Clerk confirms the address."), None).unwrap();
    assert!(text.contains("<text>Clerk confirms the address.</text>"), "{text}");
}

fn spec_steps() -> Vec<SpecStep> {
    vec![
        SpecStep {
            id: "c1aaa".into(),
            number: 1,
            text: "Customer places an order.".into(),
        },
        SpecStep {
            id: "c2aaa".into(),
            number: 2,
            text: "Packer packs \"the\" shipment.".into(),
        },
    ]
}

const ARTIFACT: &str = "script:component://site/test/acceptance/Fulfil.spec.js";

fn scenario() -> Reference {
    Reference::parse("site:scenario/Fulfil").unwrap()
}

fn hemp_text() -> Text {
    let text = new_scenario_text("story/Fulfil", "Fulfil Order", &steps()).unwrap();
    Text {
        root_id: "r".into(),
        relative: "site/hemp/scenario/Fulfil.xml".into(),
        base: Some(sha256(text.as_bytes())),
        text,
    }
}

fn new_spec() -> Text {
    Text {
        root_id: "r".into(),
        relative: "site/test/acceptance/Fulfil.spec.js".into(),
        base: None,
        text: String::new(),
    }
}

#[test]
fn save_as_spec_writes_the_link_and_the_tags_in_one_change_set() {
    let (changes, added) = plan_spec(
        &hemp_text(),
        "site",
        &scenario(),
        "Fulfil Order",
        &spec_steps(),
        &new_spec(),
        false,
        ARTIFACT,
    )
    .unwrap();
    assert_eq!(added, 2);
    assert_eq!(changes.len(), 2);
    let hemp = changes
        .iter()
        .find(|change| change.relative == "site/hemp/scenario/Fulfil.xml")
        .unwrap();
    assert!(hemp.base_hash.is_some());
    let hemp = hemp.text.as_deref().unwrap();
    assert!(
        hemp.contains(&format!(
            "title=\"Fulfil Order\" xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\" xsi:noNamespaceSchemaLocation=\"http://moqui.org/xsd/mr-hemp.xsd\">\n    <link type=\"spec\" artifact=\"{ARTIFACT}\"/>\n    <step id=\"c1aaa\">"
        )),
        "{hemp}"
    );
    let spec = changes
        .iter()
        .find(|change| change.relative == "site/test/acceptance/Fulfil.spec.js")
        .unwrap();
    assert!(spec.base_hash.is_none(), "the spec is made");
    let spec = spec.text.as_deref().unwrap();
    assert_eq!(
        spec,
        format!(
            "// The High Level Test Scenario Fulfil Order (site:scenario/Fulfil): a feature for each of its steps, made by Save as spec in\n\
             // Dev AIDE (Review › Test Scenario). A feature is ignored until its test is written: write its when and then,\n\
             // or its expect, and take out its ignore line.\n\
             // Run: ./moq accept site --spec Fulfil\n\
             // {TAG} site:scenario/Fulfil\n\
             spec({{}})\n\
             \n\
             // {TAG} site:scenario/Fulfil#c1aaa\n\
             feature(\"1. Customer places an order.\", {{\n    ignore: \"not written yet\",\n    expect() {{\n        true\n    }},\n}})\n\
             \n\
             // {TAG} site:scenario/Fulfil#c2aaa\n\
             feature(\"2. Packer packs \\\"the\\\" shipment.\", {{\n    ignore: \"not written yet\",\n    expect() {{\n        true\n    }},\n}})\n"
        )
    );
    // the spec parses and registers as the harness rewrites it: a feature for each step, each a condition of `true`
    let rewritten = moqui_devkit::testkit::rewrite::rewrite_spec(spec).unwrap();
    assert_eq!(rewritten.conditions.len(), 2);
}

#[test]
fn save_as_spec_again_adds_the_features_of_new_steps_only() {
    let (changes, _) = plan_spec(
        &hemp_text(),
        "site",
        &scenario(),
        "Fulfil Order",
        &spec_steps()[..1],
        &new_spec(),
        false,
        ARTIFACT,
    )
    .unwrap();
    let written_hemp = changes[0].text.clone().unwrap();
    let written_spec = changes
        .iter()
        .find(|change| change.relative.ends_with(".spec.js"))
        .and_then(|change| change.text.clone())
        .unwrap();
    // the developer wrote the first feature's test; a step was added to the scenario since
    let edited = written_spec.replace("    ignore: \"not written yet\",\n", "");
    let hemp = Text {
        base: Some(sha256(written_hemp.as_bytes())),
        text: written_hemp,
        ..hemp_text()
    };
    let spec = Text {
        base: Some(sha256(edited.as_bytes())),
        text: edited.clone(),
        ..new_spec()
    };
    let (changes, added) = plan_spec(
        &hemp,
        "site",
        &scenario(),
        "Fulfil Order",
        &spec_steps(),
        &spec,
        true,
        ARTIFACT,
    )
    .unwrap();
    assert_eq!(added, 1);
    assert_eq!(changes.len(), 1, "the link is there: only the spec changes");
    let text = changes[0].text.as_deref().unwrap();
    assert!(text.starts_with(edited.trim_end()), "{text}");
    assert!(text.ends_with(&format!(
        "\n\n// {TAG} site:scenario/Fulfil#c2aaa\nfeature(\"2. Packer packs \\\"the\\\" shipment.\", {{\n    ignore: \"not written yet\",\n    expect() {{\n        true\n    }},\n}})\n"
    )));
    // nothing new: nothing written
    let spec = Text {
        base: Some(sha256(text.as_bytes())),
        text: text.to_string(),
        ..new_spec()
    };
    let (changes, added) = plan_spec(
        &hemp,
        "site",
        &scenario(),
        "Fulfil Order",
        &spec_steps(),
        &spec,
        true,
        ARTIFACT,
    )
    .unwrap();
    assert!(changes.is_empty() && added == 0);
}

#[test]
fn save_as_spec_refuses_a_spec_of_another() {
    let other = Text {
        base: Some("h".into()),
        text: "feature(\"other\", { expect() { true } })\n".into(),
        ..new_spec()
    };
    let refused = plan_spec(
        &hemp_text(),
        "site",
        &scenario(),
        "Fulfil Order",
        &spec_steps(),
        &other,
        true,
        ARTIFACT,
    )
    .unwrap_err()
    .to_string();
    assert!(refused.contains("is not this scenario's spec"), "{refused}");
}

#[test]
fn the_specs_are_listed_by_suite() {
    let dir = std::env::temp_dir().join(format!("dev-aide-scenario-specs-{}", std::process::id()));
    for path in [
        "test/A.spec.js",
        "test/client/B.spec.js",
        "test/acceptance/C.spec.js",
        "test/proofs/v5/D.spec.js",
        "test/GuidedFixture.js",
    ] {
        let file = dir.join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, "").unwrap();
    }
    let found = spec_files(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    let found: Vec<(&str, &str, bool)> = found
        .iter()
        .map(|spec| (spec.path.as_str(), spec.suite, spec.client))
        .collect();
    assert_eq!(
        found,
        [
            ("test/A.spec.js", "regression", false),
            ("test/acceptance/C.spec.js", "acceptance", false),
            ("test/client/B.spec.js", "regression", true),
            ("test/proofs/v5/D.spec.js", "proofs", false),
        ]
    );
}
