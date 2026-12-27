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

//! The HEMP check's rules on small sets read by the extractor and resolved as the memory index resolves them
//! (plans/archive/Dev-HEMP.md §3.5 "The check", §8).

use super::*;
use crate::index::extract::extract;

/// The memory index of `files` (a kind, a component, a path in it or a `crate://` location, and its text), with
/// `src/pack.rs` of my-site there and an untagged file of a crate.
fn index_of(files: &[(ArtifactKind, &str, &str, &str)]) -> MemoryIndex {
    let mut index = MemoryIndex::default();
    for (kind, component, file, text) in files {
        let (location, path) = match file.strip_prefix(CRATE_SCHEME) {
            Some(path) => (file.to_string(), format!("/crates/{path}")),
            None => (
                format!("component://{component}/{file}"),
                format!("/c/{component}/{file}"),
            ),
        };
        let info = FileInfo {
            path: &path,
            location: &location,
            component,
            kind: *kind,
        };
        let read = extract(&info, text).unwrap_or_else(|err| panic!("{file}: {err}"));
        index.take_rows(path.clone(), read);
    }
    index.resolve_all(&|location: &str| {
        location.ends_with("my-site/src/pack.rs") || location == "crate://moqui-x/src/plain.rs"
    });
    index
}

/// The problems of my-site's links, every component writable but `upstream`.
fn problems_of(index: &MemoryIndex) -> Vec<Problem> {
    let scope = Scope {
        writable: &|component| component != "upstream",
    };
    index_problems(index, &["my-site".to_string()], true, &scope)
}

/// Each problem as (rule, file name, line).
fn rules(problems: &[Problem]) -> Vec<(&str, &str, u32)> {
    let mut found: Vec<(&str, &str, u32)> = problems
        .iter()
        .map(|problem| {
            (
                problem.rule.as_str(),
                problem.path.rsplit('/').next().unwrap_or(""),
                problem.line,
            )
        })
        .collect();
    found.sort_unstable();
    found
}

fn message<'a>(problems: &'a [Problem], rule: &str) -> &'a str {
    problems
        .iter()
        .find(|problem| problem.rule == rule)
        .map_or("", |problem| problem.message.as_str())
}

const ACTORS: (ArtifactKind, &str, &str, &str) = (
    ArtifactKind::Hemp,
    "my-site",
    "hemp/actors.xml",
    r#"<actors><actor name="Packer"/></actors>"#,
);

const STORY: (ArtifactKind, &str, &str, &str) = (
    ArtifactKind::Hemp,
    "my-site",
    "hemp/story/FulfilOrder.xml",
    r#"<process-story title="Fulfil Order">
    <activity id="a7k2" actors="Packer"><action>packs the shipment</action></activity>
    <activity id="a6al" actors="Packer" was="story/Old#a6al"><action>weighs it</action></activity>
    <activity id="a9m4" removed="true"/>
</process-story>"#,
);

#[test]
fn a_link_or_tag_to_nothing_is_broken_and_one_into_a_component_not_loaded_is_not_verifiable() {
    let index = index_of(&[
        ACTORS,
        STORY,
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/story/Other.xml",
            r#"<process-story title="Other"><activity id="a3mv" actors="Packer"><action>moves</action></activity>
            </process-story>"#,
        ),
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/story/Ship.xml",
            r#"<process-story title="Ship"><activity id="a4tc" actors="Shipper"><action>ships it</action></activity></process-story>"#,
        ),
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/outline/Pack.xml",
            r#"<screen-outline title="Pack"><section id="s1aa"><element id="e3m9">
    <link type="designs" ref="story/FulfilOrder#a7k2"/>
    <link type="designs" ref="story/FulfilOrder#a3mv"/>
    <link type="designs" ref="story/FulfilOrder#a9m4"/>
    <link type="designs" ref="mantle-usl:story/PackShipment#a1b2"/>
    <field id="f2rd"><link type="maps" artifact="field:mantle.shipment.ShipmentItem.quantity"/></field>
    <field id="f3rd"><link type="maps" artifact="field:moqui.basic.Enumeration.nope"/></field>
</element></section></screen-outline>"#,
        ),
        (
            ArtifactKind::Entity,
            "framework",
            "entity/BasicEntities.xml",
            r#"<entities><entity entity-name="Enumeration" package="moqui.basic"><field name="enumId" type="id" is-pk="true"/></entity></entities>"#,
        ),
        (
            ArtifactKind::Board,
            "my-site",
            "hemp/board/Overview.excalidraw",
            r#"{"elements":[
{"id":"one","type":"rectangle","link":"hemp:my-site:story/FulfilOrder#a0zz"},
{"id":"two","type":"rectangle","link":"hemp:my-site:story/FulfilOrder#a7k2"}]}"#,
        ),
    ]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [
            ("hemp.broken", "Overview.excalidraw", 2),
            ("hemp.broken", "Pack.xml", 3),
            ("hemp.broken", "Pack.xml", 4),
            ("hemp.broken", "Pack.xml", 7),
            ("hemp.broken", "Ship.xml", 1),
            ("hemp.unverifiable", "Pack.xml", 5),
            ("hemp.unverifiable", "Pack.xml", 6),
        ],
        "{problems:#?}"
    );
    let at = |path: &str, line: u32| -> &str {
        problems
            .iter()
            .find(|problem| problem.path.ends_with(path) && problem.line == line)
            .map_or("", |problem| problem.message.as_str())
    };
    // an activity of the id in another story: where it may have moved
    assert!(
        at("Pack.xml", 3).ends_with("moved to my-site:story/Other#a3mv?"),
        "{}",
        at("Pack.xml", 3)
    );
    assert!(at("Pack.xml", 4).contains("which is removed"), "{}", at("Pack.xml", 4));
    // an entity of the package is loaded, so its missing field is broken; mantle is not, so its field is not verifiable
    assert!(at("Pack.xml", 7).contains("does not exist"), "{}", at("Pack.xml", 7));
    assert!(at("Pack.xml", 6).contains("mantle"), "{}", at("Pack.xml", 6));
    assert!(
        at("Pack.xml", 5).contains("mantle-usl is not loaded"),
        "{}",
        at("Pack.xml", 5)
    );
    // an actor actors.xml does not define
    assert_eq!(
        at("Ship.xml", 1),
        "the actor Shipper is not defined in my-site's actors.xml"
    );
}

#[test]
fn a_built_for_link_needs_a_tag_in_a_writable_component_and_a_tag_needs_its_link() {
    let index = index_of(&[
        ACTORS,
        STORY,
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/outline/Pack.xml",
            r#"<screen-outline title="Pack">
    <link type="implements" artifact="screen:component://my-site/screen/Pack.xml"/>
    <section id="s1aa"><element id="e3m9">
        <link type="designs" ref="story/FulfilOrder#a7k2"/>
        <link type="implements" artifact="form:component://my-site/screen/Pack.xml#PackForm"/>
        <link type="code" file="src/pack.rs"/>
    </element></section>
</screen-outline>"#,
        ),
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/process/Ship.xml",
            r#"<process-outline title="Ship">
    <link type="implements" artifact="service:upstream.ShipServices.ship#Order"/>
</process-outline>"#,
        ),
        (
            ArtifactKind::Screen,
            "my-site",
            "screen/Pack.xml",
            r#"<screen>
    <widgets>
        <!-- hemp: my-site:outline/Pack#e3m9 -->
        <form-single name="PackForm"/>
        <!-- hemp: my-site:outline/Pack#e3m9 -->
        <form-single name="OtherForm"/>
    </widgets>
</screen>"#,
        ),
        (
            ArtifactKind::Service,
            "upstream",
            "service/upstream/ShipServices.xml",
            r#"<services><service verb="ship" noun="Order"/></services>"#,
        ),
    ]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [
            // the screen has no tag naming the outline, and the code file none at all
            ("hemp.unlinked", "Pack.xml", 6),
            ("hemp.untagged", "Pack.xml", 2),
            ("hemp.untagged", "Pack.xml", 6),
        ],
        "{problems:#?}"
    );
    // the form's tag names its element, which implements it; the other form's tag names an element with no link to it;
    // the upstream service needs no tag
    assert!(
        message(&problems, "hemp.unlinked").contains("OtherForm"),
        "{problems:#?}"
    );
    assert!(
        message(&problems, "hemp.untagged").contains("hemp: my-site:outline/Pack"),
        "{problems:#?}"
    );
}

/// A spec made by Save as spec (P5, §3.4): the scenario's `spec` link covers its own tag and each step's tag above the
/// feature made for it, which no step links itself; a step's tag in a spec the scenario does not link is unlinked.
#[test]
fn a_scenarios_spec_link_covers_the_tags_of_its_steps() {
    let tag = concat!("hemp", ":");
    let spec = |name: &str| {
        format!(
            "// {tag} my-site:scenario/FulfilOrder\nspec({{}})\n\n// {tag} my-site:scenario/FulfilOrder#c5jx\nfeature(\"{name}\", {{ expect() {{ true }} }})\n"
        )
    };
    let (linked, other) = (spec("1. packs"), spec("other"));
    let index = index_of(&[
        ACTORS,
        STORY,
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/scenario/FulfilOrder.xml",
            r#"<test-scenario story="story/FulfilOrder">
    <link type="spec" artifact="script:component://my-site/test/FulfilOrder.spec.js"/>
    <step id="c5jx"><text>Packer packs it.</text><link type="tests" ref="story/FulfilOrder#a7k2"/></step>
</test-scenario>"#,
        ),
        (ArtifactKind::Script, "my-site", "test/FulfilOrder.spec.js", &linked),
        (ArtifactKind::Script, "my-site", "test/Other.spec.js", &other),
    ]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [
            ("hemp.unlinked", "Other.spec.js", 1),
            ("hemp.unlinked", "Other.spec.js", 4),
        ],
        "{problems:#?}"
    );
}

/// A link whose activity says something else than its pin is changed since, one with no pin is not reported, and one to
/// a tombstone is broken and nothing else. A pin on a type that takes none is a problem of the link's type.
#[test]
fn a_link_is_changed_since_when_its_activity_no_longer_says_what_its_pin_has() {
    let packs = crate::hemp::pin::Said::new("Packer", "", "packs the shipment").pin();
    let outline = format!(
        r#"<screen-outline title="Pack"><section id="s1aa"><element id="e3m9">
    <link type="designs" ref="story/FulfilOrder#a7k2" pin="{packs}"/>
    <link type="designs" ref="story/FulfilOrder#a6al" pin="{packs}"/>
    <link type="designs" ref="story/FulfilOrder#a9m4" pin="{packs}"/>
    <link type="target" ref="outline/Pack" pin="{packs}"/>
</element><element id="e4aa">
    <link type="designs" ref="story/FulfilOrder#a6al"/>
</element></section></screen-outline>"#
    );
    // of a review only the last round's: the one before is a record of what was reviewed then
    let round = |id: &str| {
        format!(
            r#"<round><item id="{id}"><link type="reviews" ref="story/FulfilOrder#a6al" pin="{packs}"/></item></round>"#
        )
    };
    let review = format!(
        "<implementation-review story=\"story/FulfilOrder\">\n{}\n{}\n</implementation-review>",
        round("v1aa"),
        round("v2aa")
    );
    let index = index_of(&[
        ACTORS,
        STORY,
        (ArtifactKind::Hemp, "my-site", "hemp/outline/Pack.xml", &outline),
        (ArtifactKind::Hemp, "my-site", "hemp/review/FulfilOrder.xml", &review),
    ]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [
            ("hemp.broken", "Pack.xml", 4),
            ("hemp.changed", "FulfilOrder.xml", 3),
            ("hemp.changed", "Pack.xml", 3),
        ],
        "{problems:#?}"
    );
    let changed = problems
        .iter()
        .find(|problem| problem.rule == CHANGED && problem.message.contains("outline/Pack"))
        .map_or("", |problem| problem.message.as_str());
    assert!(
        changed.starts_with("my-site:story/FulfilOrder#a6al was changed since my-site:outline/Pack#e3m9 ")
            && changed.contains("--repin my-site:outline/Pack#e3m9"),
        "{changed}"
    );
    let text = file_problems(
        "Pack.xml",
        "component://my-site/hemp/outline/Pack.xml",
        "my-site",
        &outline,
    );
    assert_eq!(rules(&text), [("hemp.type", "Pack.xml", 5)]);
    assert!(message(&text, TYPE).ends_with("remove the pin"), "{text:?}");
}

/// Only `spec` covers its file's items (`covers_items`): a process step's tag on the service its outline implements, and
/// an outline element's tag on its outline's prototype screen, each stay unlinked, the element's tag on a form it links
/// not.
#[test]
fn no_other_link_covers_the_tags_of_its_files_items() {
    let tag = concat!("hemp", ":");
    let screen = format!(
        "<!-- {tag} my-site:outline/Pack#e3m9 -->\n<screen>\n    <widgets>\n        <!-- {tag} my-site:outline/Pack#e3m9 -->\n        <form-single name=\"PackForm\"/>\n        <!-- {tag} my-site:outline/Pack#e3m9 -->\n        <form-single name=\"OtherForm\"/>\n    </widgets>\n</screen>"
    );
    let services = format!(
        "<services>\n    <!-- {tag} my-site:process/Ship my-site:process/Ship#t1aa -->\n    <service verb=\"ship\" noun=\"Order\"/>\n</services>"
    );
    let index = index_of(&[
        ACTORS,
        STORY,
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/outline/Pack.xml",
            r#"<screen-outline title="Pack">
    <link type="prototype" artifact="screen:component://my-site/screen/Pack.xml"/>
    <section id="s1aa"><element id="e3m9">
        <link type="designs" ref="story/FulfilOrder#a7k2"/>
        <link type="implements" artifact="form:component://my-site/screen/Pack.xml#PackForm"/>
    </element></section>
</screen-outline>"#,
        ),
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/process/Ship.xml",
            r#"<process-outline title="Ship">
    <link type="implements" artifact="service:my.site.ShipServices.ship#Order"/>
    <step id="t1aa"><text>ship it</text></step>
</process-outline>"#,
        ),
        (ArtifactKind::Screen, "my-site", "screen/Pack.xml", &screen),
        (
            ArtifactKind::Service,
            "my-site",
            "service/my/site/ShipServices.xml",
            &services,
        ),
    ]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [
            // the outline's prototype link has no tag naming the outline: the screen's tag names the element
            ("hemp.unlinked", "Pack.xml", 2),
            ("hemp.unlinked", "Pack.xml", 7),
            ("hemp.unlinked", "ShipServices.xml", 3),
            ("hemp.untagged", "Pack.xml", 2),
        ],
        "{problems:#?}"
    );
    assert!(
        message(&problems, "hemp.unlinked").contains("my-site:outline/Pack#e3m9"),
        "{problems:#?}"
    );
}

#[test]
fn a_detail_loop_across_two_stories_is_an_error_at_each_stories_link() {
    let index = index_of(&[
        ACTORS,
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/story/Summary.xml",
            r#"<process-story title="Summary">
    <activity id="a1sm" actors="Packer" detail="story/Fulfil"><action>fulfils</action></activity>
</process-story>"#,
        ),
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/story/Fulfil.xml",
            r#"<process-story title="Fulfil">
    <activity id="a2fl" actors="Packer"><action>packs</action></activity>
    <activity id="a3lp" actors="Packer" detail="story/Summary"><action>goes back</action></activity>
    <activity id="a4nx" actors="Packer" detail="story/Leaf"><action>goes on</action></activity>
</process-story>"#,
        ),
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/story/Leaf.xml",
            r#"<process-story title="Leaf"><activity id="a5lf" actors="Packer"><action>ends</action></activity>
            </process-story>"#,
        ),
    ]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [("hemp.loop", "Fulfil.xml", 3), ("hemp.loop", "Summary.xml", 2)],
        "{problems:#?}"
    );
    assert!(problems.iter().all(|problem| problem.severity == Severity::Error));
    assert!(
        problems.iter().any(|problem| problem
            .message
            .contains("my-site:story/Fulfil → my-site:story/Summary → my-site:story/Fulfil")),
        "{problems:#?}"
    );
}

/// A story's new text whose detail would close a loop with the stories the index has is named for the save to refuse
/// (§3.5); one that does not is not.
#[test]
fn a_storys_new_text_that_would_make_a_detail_loop_is_named() {
    let index = index_of(&[
        ACTORS,
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/story/Summary.xml",
            r#"<process-story title="Summary">
    <activity id="a1sm" actors="Packer" detail="story/Fulfil"><action>fulfils</action></activity>
</process-story>"#,
        ),
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/story/Fulfil.xml",
            r#"<process-story title="Fulfil"><activity id="a2fl" actors="Packer"><action>packs</action></activity>
            </process-story>"#,
        ),
    ]);
    let source = MemorySource::new(&index);
    let text_of = |text: &str| {
        let info = FileInfo {
            path: "/c/my-site/hemp/story/Fulfil.xml",
            location: "component://my-site/hemp/story/Fulfil.xml",
            component: "my-site",
            kind: ArtifactKind::Hemp,
        };
        extract(&info, text).unwrap()
    };
    let looping = text_of(
        r#"<process-story title="Fulfil">
    <activity id="a2fl" actors="Packer" detail="story/Summary"><action>goes back</action></activity>
</process-story>"#,
    );
    assert_eq!(
        text_loop(&source, &looping).as_deref(),
        Some("the detailed stories would loop: my-site:story/Fulfil → my-site:story/Summary → my-site:story/Fulfil")
    );
    let fine = text_of(
        r#"<process-story title="Fulfil">
    <activity id="a2fl" actors="Packer" detail="story/Other"><action>goes on</action></activity>
</process-story>"#,
    );
    assert_eq!(text_loop(&source, &fine), None);
}

#[test]
fn an_alias_names_the_new_reference_and_a_wrong_kind_of_target_is_named() {
    let index = index_of(&[
        ACTORS,
        STORY,
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/outline/Pack.xml",
            r#"<screen-outline title="Pack"><section id="s1aa"><element id="e3m9">
    <link type="designs" ref="story/Old#a6al"/>
    <link type="designs" ref="actors#Packer"/>
</element></section></screen-outline>"#,
        ),
    ]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [("hemp.alias", "Pack.xml", 2), ("hemp.kind", "Pack.xml", 3)],
        "{problems:#?}"
    );
    assert!(
        message(&problems, "hemp.alias").ends_with("it is my-site:story/FulfilOrder#a6al now"),
        "{problems:#?}"
    );
    assert!(
        message(&problems, "hemp.kind").contains("an actor: it points to activity only"),
        "{problems:#?}"
    );
}

#[test]
fn a_files_text_has_its_duplicate_ids_wrong_link_types_ideas_and_sentences() {
    let path = "/c/my-site/hemp/outline/Pack.xml";
    let problems = file_problems(
        path,
        "component://my-site/hemp/outline/Pack.xml",
        "my-site",
        r#"<screen-outline title="Pack"><section id="s1aa">
    <element id="e1aa"><link type="reviews" ref="story/F#a7k2"/>
        <link type="designs" artifact="screen:component://my-site/screen/A.xml"/>
        <link type="bogus" ref="story/F"/>
        <link type="designs" ref="::"/></element>
    <element id="e1aa"/>
</section></screen-outline>"#,
    );
    assert_eq!(
        rules(&problems),
        [
            ("hemp.broken", "Pack.xml", 5),
            ("hemp.duplicate-id", "Pack.xml", 6),
            ("hemp.type", "Pack.xml", 2),
            ("hemp.type", "Pack.xml", 3),
            ("hemp.type", "Pack.xml", 4),
        ],
        "{problems:#?}"
    );
    assert_eq!(
        problems
            .iter()
            .find(|problem| problem.rule == DUPLICATE_ID)
            .map(|problem| problem.severity),
        Some(Severity::Error)
    );
    assert!(
        problems.iter().any(|problem| problem
            .message
            .starts_with("a reviews link may not be written in an outline-element")),
        "{problems:#?}"
    );
    assert!(
        problems
            .iter()
            .any(|problem| problem.message.starts_with("a designs link takes ref")),
        "{problems:#?}"
    );
    let ideas = file_problems(
        "/c/my-site/hemp/requirements.xml",
        "component://my-site/hemp/requirements.xml",
        "my-site",
        r#"<requirements>
    <idea id="i1aa" status="incorporated"><text>One</text></idea>
    <idea id="i2bb" status="incorporated"><text>Two</text><link type="incorporates" ref="story/F#a7k2"/></idea>
    <idea id="i3cc"><text>Open</text></idea>
</requirements>"#,
    );
    assert_eq!(rules(&ideas), [("hemp.idea", "requirements.xml", 2)]);
    let story = file_problems(
        "/c/my-site/hemp/story/F.xml",
        "component://my-site/hemp/story/F.xml",
        "my-site",
        r#"<process-story title="F">
    <activity id="a1aa"><action>packs</action></activity>
    <activity id="a2bb" actors="System"><action>reserves</action></activity>
    <activity id="a3cc" actors="Packer"><action>Enters the weight</action></activity>
    <activity id="a4dd" actors="Packer"><action>records the weight</action></activity>
    <activity id="a5ee" removed="true"/>
</process-story>"#,
    );
    assert_eq!(
        rules(&story),
        [
            ("hemp.story.no-actor", "F.xml", 2),
            ("hemp.story.system-actor", "F.xml", 3),
            ("hemp.story.verb", "F.xml", 4),
        ]
    );
    // a board that does not read
    let board = file_problems(
        "/c/my-site/hemp/board/B.excalidraw",
        "component://my-site/hemp/board/B.excalidraw",
        "my-site",
        "{\"elements\": [",
    );
    assert_eq!(rules(&board).first().map(|rule| rule.0), Some("hemp.board"));
}

/// The links of one file into one package not loaded are one warning, with their count and the first one's column;
/// another package's are another; a tombstone's children are not checked.
#[test]
fn links_into_one_package_not_loaded_are_one_warning_a_file() {
    let index = index_of(&[
        ACTORS,
        STORY,
        (
            ArtifactKind::Hemp,
            "my-site",
            "hemp/outline/Pack.xml",
            r#"<screen-outline title="Pack"><section id="s1aa"><element id="e3m9">
    <field id="f1aa"><link type="maps" artifact="field:mantle.order.OrderHeader.statusId"/></field>
    <field id="f2aa"><link type="maps" artifact="field:mantle.order.OrderItem.quantity"/></field>
    <field id="f3aa"><link type="maps" artifact="field:mantle.order.OrderItem.productId"/></field>
    <field id="f4aa"><link type="maps" artifact="field:mantle.party.Party.partyId"/></field>
</element></section></screen-outline>"#,
        ),
    ]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [
            ("hemp.unverifiable", "Pack.xml", 2),
            ("hemp.unverifiable", "Pack.xml", 5)
        ],
        "{problems:#?}"
    );
    assert!(
        problems[0]
            .message
            .ends_with("anything in mantle.order, so it is not verifiable (and 2 more links into it in this file)"),
        "{problems:#?}"
    );
    assert_eq!(problems[0].column, 22);
    let story = file_problems(
        "/c/my-site/hemp/story/F.xml",
        "component://my-site/hemp/story/F.xml",
        "my-site",
        r#"<process-story title="F"><activity id="a1aa" removed="true"><action>Enters it</action></activity>
</process-story>"#,
    );
    assert!(story.is_empty(), "{story:#?}");
}

#[test]
fn a_change_that_breaks_a_link_names_the_link_and_where_its_target_may_have_moved() {
    let problem = broken_link_problem(&BrokenLink {
        path: "/c/my-site/hemp/outline/Pack.xml".to_string(),
        line: 4,
        column: 13,
        ref_type: "hemp-implements".to_string(),
        from: "outline:my-site:outline/Pack".to_string(),
        to_name: "form:component://my-site/screen/Pack.xml#PackForm".to_string(),
        target: "form:component://my-site/screen/Pack.xml#PackForm".to_string(),
        cause: "/c/my-site/screen/Pack.xml".to_string(),
        moved_to: vec!["form:component://my-site/screen/Ship.xml#PackForm".to_string()],
    });
    assert_eq!((problem.rule.as_str(), problem.line, problem.column), (BROKEN, 4, 13));
    assert!(
        problem
            .message
            .ends_with("moved to form:component://my-site/screen/Ship.xml#PackForm?"),
        "{}",
        problem.message
    );
}

const INTERFACE: (ArtifactKind, &str, &str, &str) = (
    ArtifactKind::Hemp,
    "my-site",
    "hemp/interface/Mail.xml",
    r#"<system-interface title="Mail">
    <link type="code" file="crate://moqui-x/src/smtp.rs"/>
    <link type="code" file="crate://moqui-x/src/plain.rs"/>
    <link type="code" file="crate://moqui-x/src/gone.rs"/>
</system-interface>"#,
);

/// The framework's Rust (§3.4) is linked and tagged as a component's: a link and its tag find each other, a file with no
/// tag, one not there and a tag with no link are told, and the tags are checked only when the crates are asked for.
#[test]
fn a_crates_file_is_linked_and_tagged_both_ways() {
    let rust = (
        ArtifactKind::Rust,
        "framework",
        "crate://moqui-x/src/smtp.rs",
        "// hemp: my-site:interface/Mail\nfn a() {}\n// hemp: my-site:story/Old#a6al\nfn b() {}\n\
         // hemp: my-site:story/Nope\nfn c() {}\n// hemp: other:story/X\nfn d() {}\n",
    );
    let index = index_of(&[ACTORS, STORY, INTERFACE, rust]);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [
            ("hemp.alias", "smtp.rs", 3),
            ("hemp.broken", "Mail.xml", 4),
            ("hemp.broken", "smtp.rs", 5),
            ("hemp.unlinked", "smtp.rs", 3),
            ("hemp.untagged", "Mail.xml", 3),
            ("hemp.unverifiable", "smtp.rs", 7)
        ],
        "{problems:#?}"
    );
    let scope = Scope { writable: &|_| true };
    let without = index_problems(&index, &["my-site".to_string(), "framework".to_string()], false, &scope);
    assert!(
        without.iter().all(|problem| problem.path.ends_with("Mail.xml")),
        "{without:#?}"
    );
}

/// A page of the documentation and the story it documents name each other: a link with no tag in the page is untagged, a tag
/// with no link unlinked, and a page that is not there broken.
#[test]
fn a_page_is_linked_and_tagged_both_ways() {
    let story = |link: &str| {
        format!(
            r#"<process-story title="Fulfil Order">{link}
    <activity id="a7k2" actors="Packer"><action>packs the shipment</action></activity></process-story>"#
        )
    };
    let page = |text: &'static str| (ArtifactKind::Doc, "my-site", "docs/Packing.md", text);
    let tagged = page("# Packing\n<!-- hemp: my-site:story/FulfilOrder -->\n");
    let found = |link: &str, page: (ArtifactKind, &str, &str, &str)| {
        let text = story(link);
        let index = index_of(&[
            ACTORS,
            (ArtifactKind::Hemp, "my-site", "hemp/story/FulfilOrder.xml", &text),
            page,
        ]);
        let problems = problems_of(&index);
        rules(&problems)
            .into_iter()
            .map(|(rule, file, _)| (rule.to_string(), file.to_string()))
            .collect::<Vec<_>>()
    };
    let link = r#"<link type="documents" file="docs/Packing.md"/>"#;
    let of = |rule: &str, file: &str| vec![(rule.to_string(), file.to_string())];
    assert_eq!(found(link, tagged), []);
    assert_eq!(found("", tagged), of(UNLINKED, "Packing.md"));
    // a page with no tag is no artifact, so the test's index does not know it is there
    assert_eq!(found(link, page("# Packing\n")), of(BROKEN, "FulfilOrder.xml"));
    // a page tagged for another design only
    let other = page("# Packing\n<!-- hemp: my-site:story/FulfilOrder#a7k2 -->\n");
    assert_eq!(
        found(link, other),
        [
            (UNLINKED.to_string(), "Packing.md".to_string()),
            (UNTAGGED.to_string(), "FulfilOrder.xml".to_string())
        ]
    );
    let text = story(r#"<link type="documents" file="docs/plans/Next.md"/>"#);
    let problems = file_problems("s.xml", "component://my-site/hemp/story/S.xml", "my-site", &text);
    assert!(message(&problems, BROKEN).contains("is not a page"), "{problems:?}");
}

#[test]
fn what_looks_like_a_secret_in_a_deployment_plan_is_told_without_its_text() {
    let text = r#"<deployment-plan title="Go live">
    <environment id="e1aa" title="Production"><text>the shop's work</text>
        <notes>https://deploy:example1@erp.example.com</notes></environment>
    <environment id="e2aa" removed="true"><notes>password=example1</notes></environment>
    <step id="c1aa" actors="Packer"><text>signs in with the password the administrator gives them</text></step>
</deployment-plan>"#;
    let problems = file_problems("p.xml", "component://my-site/hemp/deployment/P.xml", "my-site", text);
    assert_eq!(rules(&problems), [(SECRET, "p.xml", 3)]);
    assert!(!problems[0].message.contains("example1"), "{}", problems[0].message);
}

/// Without the crates' source, as in a package, a link to one of its files is not verifiable, and said once for a crate.
#[test]
fn a_link_to_a_crates_file_is_not_verifiable_without_the_source() {
    let mut index = index_of(&[ACTORS, STORY, INTERFACE]);
    index.resolve_all(&|_| false);
    let problems = problems_of(&index);
    assert_eq!(
        rules(&problems),
        [("hemp.unverifiable", "Mail.xml", 2)],
        "{problems:#?}"
    );
}

/// A script the index reads as an artifact of its own is linked as a code file, by its path, with its tag.
#[test]
fn a_code_link_names_a_script_by_its_path() {
    let process = (
        ArtifactKind::Hemp,
        "my-site",
        "hemp/process/Text.xml",
        r#"<process-outline title="Text">
    <link type="code" file="service/my/Text.js"/>
    <link type="code" file="service/my/Plain.js"/>
</process-outline>"#,
    );
    let tagged = (
        ArtifactKind::Script,
        "my-site",
        "service/my/Text.js",
        "// hemp: my-site:process/Text\nconst a = 1\n",
    );
    let plain = (ArtifactKind::Script, "my-site", "service/my/Plain.js", "const a = 1\n");
    let index = index_of(&[process, tagged, plain]);
    let problems = problems_of(&index);
    assert_eq!(rules(&problems), [("hemp.untagged", "Text.xml", 3)], "{problems:#?}");
}

/// A template is linked as a code file: a `.fancy` and an XML include have their tags read, on a line of their own.
#[test]
fn a_code_link_names_a_template_by_its_path() {
    let process = (
        ArtifactKind::Hemp,
        "my-site",
        "hemp/process/Papers.xml",
        r#"<process-outline title="Papers">
    <link type="code" file="template/my/Note.print.html.fancy"/>
    <link type="code" file="template/my/Lines.xml"/>
    <link type="code" file="template/my/Plain.xml"/>
</process-outline>"#,
    );
    let template = |file: &'static str, text: &'static str| (ArtifactKind::ScreenText, "my-site", file, text);
    let index = index_of(&[
        process,
        template(
            "template/my/Note.print.html.fancy",
            "<#-- hemp: my-site:process/Papers -->\n<p>${note}</p>\n",
        ),
        template(
            "template/my/Lines.xml",
            "<?xml version=\"1.0\"?>\n<!-- hemp: my-site:process/Papers -->\n<widgets><label text=\"a\"/></widgets>\n",
        ),
        template("template/my/Plain.xml", "<widgets/>\n"),
    ]);
    let problems = problems_of(&index);
    // the file without a tag is not in the index, so only its location tells whether it exists
    assert_eq!(problems.len(), 1, "{problems:#?}");
    assert_eq!(problems[0].line, 4, "{problems:#?}");
}

/// The HEMP roots' schema applies to a component's own HEMP set, by the path in the component: not to a file named like
/// one elsewhere, nor under a `hemp/` directory above the component.
#[test]
fn the_hemp_roots_schema_applies_only_under_the_components_hemp() {
    use crate::schema::root_applies;
    assert!(root_applies("actors", Some("hemp/actors.xml")));
    assert!(root_applies("process-story", Some("hemp/story/F.xml")));
    assert!(!root_applies("actors", Some("data/actors.xml")));
    assert!(!root_applies("actors", Some("data/hemp/actors.xml")));
    assert!(!root_applies("requirements", Some("hemp.xml")));
    assert!(!root_applies("actors", None));
    assert!(root_applies("screen", Some("screen/A.xml")));
    assert!(root_applies("screen", None));
    assert!(!root_applies("entity-facade-xml", Some("data/A.xml")));
    // a component under a directory named hemp: its data file is not a HEMP file
    let dir = std::env::temp_dir().join(format!("moqui-hemp-roots-{}", std::process::id()));
    let component = dir.join("hemp/my-site");
    std::fs::create_dir_all(component.join("data")).unwrap();
    std::fs::create_dir_all(component.join("hemp")).unwrap();
    std::fs::write(component.join("component.xml"), "<component name=\"my-site\"/>").unwrap();
    let xsd = moqui_core::context::framework_dir().join("xsd");
    let root = MNode::parse_text("a", "<actors><actor bogus=\"1\"/></actors>").unwrap();
    let data = crate::check::schema_problems(
        &xsd,
        &root,
        &component.join("data/actors.xml").display().to_string(),
        "",
    );
    let hemp = crate::check::schema_problems(
        &xsd,
        &root,
        &component.join("hemp/actors.xml").display().to_string(),
        "",
    );
    let _ = std::fs::remove_dir_all(&dir);
    assert!(data.is_empty(), "{data:#?}");
    assert!(!hemp.is_empty());
}
