use super::*;
use crate::hemp::links::rewrite_tokens;

const STORY: &str = r#"<process-story title="Fulfil Order">
    <activity id="a2xp" actors="Customer site:Clerk" detail="story/Ordering"><action>places an order</action></activity>
</process-story>
"#;

/// Another component's outline, linking to the story's activity and to the story.
const OTHER_OUTLINE: &str = r#"<screen-outline title="Pack">
    <link type="implements" artifact="screen:component://other/screen/Pack.xml"/>
    <section id="s1aa"><element id="e3m9">
        <link type="designs" ref="site:story/Fulfil#a2xp"/>
        <link type="designs" ref="site:story/FulfilAll#a2xp"/>
        <link type="target" ref="outline/Next"/>
    </element></section>
</screen-outline>
"#;

const ANALYSIS: &str = r#"<analysis story="story/Fulfil">
    <gap id="n1aa"><text>Nothing packs.</text><link type="analysed" ref="story/Fulfil#a2xp"/></gap>
</analysis>
"#;

fn file(text: &str) -> Reference {
    Reference::parse(text).unwrap()
}

#[test]
fn a_rename_rewrites_a_link_in_another_components_file_and_a_tag_in_an_implementation_file() {
    let mut remap = Remap::default();
    remap.add(file("site:story/Fulfil"), file("site:story/FulfilOrder"));
    remap.add(file("site:analysis/Fulfil"), file("site:analysis/FulfilOrder"));
    // the other component's outline: the link to the renamed story's activity, and no other
    let outline = rewrite_xml(OTHER_OUTLINE, "other", &remap).unwrap().unwrap();
    assert!(outline.contains(r#"ref="site:story/FulfilOrder#a2xp""#));
    assert!(
        outline.contains(r#"ref="site:story/FulfilAll#a2xp""#),
        "a name that only starts the same"
    );
    assert!(outline.contains(r#"ref="outline/Next""#));
    assert_eq!(
        outline.lines().filter(|line| !OTHER_OUTLINE.contains(line)).count(),
        1,
        "one line changed"
    );
    // the tag in the implementation file
    let screen = "<!-- hemp: site:story/Fulfil#a2xp -->\n<screen>\n    <!-- hemp: site:story/Fulfil -->\n    <form-single name=\"F\"/>\n</screen>\n";
    assert_eq!(
        rewrite_tokens(screen, &remap).unwrap(),
        "<!-- hemp: site:story/FulfilOrder#a2xp -->\n<screen>\n    <!-- hemp: site:story/FulfilOrder -->\n    <form-single name=\"F\"/>\n</screen>\n"
    );
    // the analysis named for the story follows it, with its alias
    let (moved, _) = moved_text(
        ANALYSIS,
        &file("site:analysis/Fulfil"),
        &file("site:analysis/FulfilOrder"),
    )
    .unwrap();
    let moved = rewrite_xml(&moved, "site", &remap).unwrap().unwrap();
    assert!(
        moved.contains(r#"<analysis story="story/FulfilOrder" was="analysis/Fulfil">"#),
        "{moved}"
    );
    assert!(moved.contains(r#"ref="story/FulfilOrder#a2xp""#));
}

#[test]
fn a_file_moved_to_another_component_keeps_its_references_and_leaves_an_alias() {
    let (moved, actors) = moved_text(STORY, &file("site:story/Fulfil"), &file("other:story/Fulfil")).unwrap();
    let outline = outline_of(&moved).unwrap();
    assert_eq!(outline.attr("was"), Some("site:story/Fulfil"));
    let activity = &outline.children[0];
    assert_eq!(activity.attr("detail"), Some("site:story/Ordering"));
    // an actor of the old component stays bare and is added to the new one's actors
    assert_eq!(activity.attr("actors"), Some("Customer site:Clerk"));
    assert!(actors.contains("Customer"));
    // a second rename keeps the list, each alias written for the file's component
    let (again, _) = moved_text(&moved, &file("other:story/Fulfil"), &file("other:story/Fulfilment")).unwrap();
    assert_eq!(
        outline_of(&again).unwrap().attr("was"),
        Some("site:story/Fulfil story/Fulfil")
    );
    let ids = index_ids(&outline_of(STORY).unwrap(), &file("site:story/Fulfil"));
    assert_eq!(ids, ["story:site:story/Fulfil", "activity:site:story/Fulfil#a2xp"]);
}

#[test]
fn an_actor_renamed_records_its_earlier_id() {
    let actors = r#"<actors>
    <actor name="Packer"/>
    <actor name="Clerk" was="Assistant"/>
</actors>
"#;
    let renamed = rename_actor_text(actors, "Clerk", "Order Clerk").unwrap();
    assert!(
        renamed.contains(r#"<actor name="Order Clerk" was="Assistant Clerk"/>"#),
        "{renamed}"
    );
    assert!(
        rename_actor_text(actors, "Clerk", "Packer").is_err(),
        "an actor of the id is there"
    );
    assert!(
        rename_actor_text(actors, "Clerk", "packer").is_err(),
        "one that differs by capitals only"
    );
    // a new name with the same id changes only the name
    let spaced = rename_actor_text(actors, "Packer", "Pack er").unwrap();
    assert!(spaced.contains(r#"<actor name="Pack er"/>"#));
    let mut remap = Remap::default();
    remap.add(file("site:actors#Clerk"), file("site:actors#OrderClerk"));
    let story = rewrite_xml(STORY, "site", &remap).unwrap().unwrap();
    assert!(story.contains(r#"actors="Customer site:OrderClerk""#), "{story}");
    let experience = r#"<experience-story actor="Clerk" title="A day"/>"#;
    assert_eq!(
        rewrite_xml(experience, "site", &remap).unwrap().unwrap(),
        r#"<experience-story actor="OrderClerk" title="A day"/>"#
    );
}

#[test]
fn a_rename_rewrites_a_reference_kept_in_a_tombstone() {
    let requirements = r#"<requirements>
    <requirement id="r1aa" removed="true"><text>Old rule.</text><link type="requires" ref="story/Fulfil#a2xp"/></requirement>
</requirements>
"#;
    let mut remap = Remap::default();
    remap.add(file("site:story/Fulfil"), file("site:story/FulfilOrder"));
    let rewritten = rewrite_xml(requirements, "site", &remap).unwrap().unwrap();
    // restored later, its link names the story as it is then
    assert!(rewritten
        .contains(r#"removed="true"><text>Old rule.</text><link type="requires" ref="story/FulfilOrder#a2xp"/>"#));
    let story = r#"<process-story title="F"><activity id="a1aa" removed="true" detail="story/Fulfil"><action>x</action></activity></process-story>"#;
    assert!(rewrite_xml(story, "site", &remap)
        .unwrap()
        .unwrap()
        .contains(r#"detail="story/FulfilOrder""#));
}

#[test]
fn a_move_to_another_component_reads_the_items_earlier_references_in_the_old_one() {
    let story = r#"<process-story title="F">
    <activity id="a1aa" actors="Packer" was="story/Old#a1aa other:story/Older#a1aa"><action>packs</action></activity>
</process-story>
"#;
    let (moved, _) = moved_text(story, &file("site:story/F"), &file("other:story/F")).unwrap();
    let activity = &outline_of(&moved).unwrap().children[0];
    assert_eq!(activity.attr("was"), Some("site:story/Old#a1aa story/Older#a1aa"));
    // within one component nothing is rewritten but the file's own alias
    let (renamed, _) = moved_text(story, &file("site:story/F"), &file("site:story/G")).unwrap();
    assert!(renamed.contains(r#"was="story/Old#a1aa other:story/Older#a1aa""#));
}

#[test]
fn a_page_link_names_its_component_once_its_file_has_moved_out_of_it() {
    let story = r#"<process-story title="F">
    <link type="documents" file="docs/Fulfil.md"/>
    <activity id="a1aa"><action>packs</action><link type="documents" file="component://other/docs/Pack.md"/></activity>
</process-story>
"#;
    let (moved, _) = moved_text(story, &file("site:story/F"), &file("other:story/F")).unwrap();
    assert!(moved.contains(r#"file="component://site/docs/Fulfil.md""#), "{moved}");
    assert!(moved.contains(r#"file="docs/Pack.md""#), "{moved}");
    // a deployment's steps name actors as activities do
    let plan = r#"<deployment-plan title="Go"><step id="c1aa" actors="Packer"/></deployment-plan>"#;
    let (moved, actors) = moved_text(plan, &file("site:deployment/Go"), &file("other:deployment/Go")).unwrap();
    assert!(actors.contains("Packer"), "{moved}");
    let mut remap = Remap::default();
    remap.add(file("site:actors#Packer"), file("site:actors#Packager"));
    let plan = rewrite_xml(plan, "site", &remap).unwrap().unwrap();
    assert!(plan.contains(r#"actors="Packager""#), "{plan}");
}
