use std::collections::HashMap;

use super::*;
use crate::hemp::read::story_rows;

const STORY: &str = r#"<process-story title="Fulfil Order">
    <description>How an order is fulfilled.</description>
    <activity id="a2xp" actors="Customer"><action>places an order</action></activity>
    <activity id="a5hd" actors="Clerk"><action>reserves inventory for the order</action></activity>
    <activity id="a7k2" actors="Packer" detail="story/PackShipment">
        <condition>When all items of the order are picked</condition>
        <action>packs the shipment</action>
    </activity>
    <alternate after="a7k2">
        <activity id="a8wn" actors="Packer"><condition>If an item is damaged</condition><action>records the damaged quantity</action></activity>
    </alternate>
    <break/>
    <activity id="a4tc" actors="Carrier" phase="later"><action>collects the shipment</action></activity>
</process-story>
"#;

fn ids(text: &str) -> Vec<String> {
    story_rows(&outline_of(text).unwrap(), "my-site", &|token| token.to_string())
        .into_iter()
        .map(|row| if row.id.is_empty() { row.kind } else { row.id })
        .collect()
}

/// The lines of `after` that differ from `before`'s, as a set: what a change touched.
fn changed_lines(before: &str, after: &str) -> Vec<String> {
    let old: Vec<&str> = before.lines().collect();
    after
        .lines()
        .filter(|line| !old.contains(line))
        .map(str::to_string)
        .collect()
}

#[test]
fn a_story_reads_as_rows_with_coarchys_sentence() {
    let rows = story_rows(&outline_of(STORY).unwrap(), "my-site", &|token| match token {
        "Packer" => "Warehouse Packer".to_string(),
        other => other.to_string(),
    });
    let packs = rows.iter().find(|row| row.id == "a7k2").unwrap();
    assert_eq!(
        packs.sentence,
        "*When all items of the order are picked,* **Warehouse Packer** packs the shipment."
    );
    assert_eq!(packs.detail_reference, "my-site:story/PackShipment");
    let damaged = rows.iter().find(|row| row.id == "a8wn").unwrap();
    assert_eq!((damaged.after.as_str(), damaged.depth), ("a7k2", 1));
    assert_eq!(rows.iter().find(|row| row.kind == "break").unwrap().key, "@5");
    assert_eq!(
        crate::hemp::read::sentence("", &["A".into(), "B".into(), "C".into()], "meet.").1,
        "A, B and C meet."
    );
}

#[test]
fn an_activity_goes_in_at_the_end_or_below_a_row_after_its_alternate_flows() {
    let fields = Fields {
        actors: Some("Clerk".into()),
        action: Some("checks the <address>".into()),
        ..Fields::default()
    };
    let at_end = add_activity_text(STORY, "a9zz", "", "", &fields).unwrap();
    assert_eq!(ids(&at_end).last().unwrap(), "a9zz");
    assert!(
        at_end.contains(r#"<activity id="a9zz" actors="Clerk"><action>checks the &lt;address&gt;</action></activity>"#)
    );
    let below = add_activity_text(STORY, "a9zz", "a7k2", "", &fields).unwrap();
    assert_eq!(ids(&below), ["a2xp", "a5hd", "a7k2", "a8wn", "a9zz", "break", "a4tc"]);
    let below_break = add_break_text(STORY, "a2xp", "").unwrap();
    assert_eq!(ids(&below_break)[..3], ["a2xp", "break", "a5hd"]);
    assert!(add_activity_text(STORY, "a2xp", "", "", &fields).is_err(), "a taken id");
    assert!(
        add_activity_text(STORY, "a9zz", "anone", "", &fields).is_err(),
        "no such row"
    );
}

#[test]
fn a_row_is_edited_in_place_and_an_empty_field_is_cleared() {
    let fields = Fields {
        actors: Some("Clerk Supervisor".into()),
        condition: Some("When stock is short".into()),
        phase: Some(String::new()),
        ..Fields::default()
    };
    let edited = update_activity_text(STORY, "a4tc", &fields).unwrap();
    let rows = story_rows(&outline_of(&edited).unwrap(), "my-site", &|token| token.to_string());
    let row = rows.iter().find(|row| row.id == "a4tc").unwrap();
    assert_eq!(
        row.text,
        "When stock is short, Clerk and Supervisor collects the shipment."
    );
    assert_eq!(row.phase, "");
    let cleared = update_activity_text(
        STORY,
        "a7k2",
        &Fields {
            condition: Some(String::new()),
            ..Fields::default()
        },
    )
    .unwrap();
    assert!(!cleared.contains("When all items"));
    // an action given again goes before the activity's links, as the schema orders them
    let linked = r#"<process-story title="Pack">
    <activity id="a1aa"><link type="documents" file="docs/Packing.md"/></activity>
</process-story>
"#;
    let action = Fields {
        action: Some("packs".into()),
        ..Fields::default()
    };
    let given = update_activity_text(linked, "a1aa", &action).unwrap();
    assert!(
        given.find("<action>").unwrap() < given.find("<link ").unwrap(),
        "{given}"
    );
    assert_eq!(changed_lines(STORY, &cleared).len(), 0, "only a line went: {cleared}");
}

#[test]
fn move_up_and_down_swaps_the_row_with_its_neighbour_and_touches_nothing_else() {
    let up = move_row_text(STORY, "a5hd", true).unwrap();
    assert_eq!(ids(&up), ["a5hd", "a2xp", "a7k2", "a8wn", "break", "a4tc"]);
    // the same lines, in another order: nothing renumbered or rewritten
    let mut before: Vec<&str> = STORY.lines().collect();
    let mut after: Vec<&str> = up.lines().collect();
    before.sort_unstable();
    after.sort_unstable();
    assert_eq!(before, after);
    // an activity moves with its alternate flow, and past a break
    let down = move_row_text(STORY, "a7k2", false).unwrap();
    assert_eq!(ids(&down), ["a2xp", "a5hd", "break", "a7k2", "a8wn", "a4tc"]);
    let back = move_row_text(&down, "a7k2", true).unwrap();
    assert_eq!(back, STORY);
    // a row inside an alternate flow moves within it; first and last are said
    assert!(move_row_text(STORY, "a2xp", true)
        .unwrap_err()
        .to_string()
        .contains("first already"));
    assert!(move_row_text(STORY, "a4tc", false)
        .unwrap_err()
        .to_string()
        .contains("last already"));
    assert!(move_row_text(STORY, "a8wn", true).is_err());
    let break_up = move_row_text(STORY, "@5", true).unwrap();
    assert_eq!(ids(&break_up), ["a2xp", "a5hd", "break", "a7k2", "a8wn", "a4tc"]);
}

#[test]
fn delete_leaves_a_tombstone_with_its_content_and_restore_drops_the_mark() {
    let deleted = delete_rows_text(STORY, &["a5hd".into(), "@5".into()]).unwrap();
    // the content stays, hidden; only the mark is new
    assert!(deleted.contains(
        r#"<activity id="a5hd" actors="Clerk" removed="true"><action>reserves inventory for the order</action></activity>"#
    ));
    assert!(!deleted.contains("<break/>"));
    let rows = story_rows(&outline_of(&deleted).unwrap(), "my-site", &|token| token.to_string());
    let tombstone = rows.iter().find(|row| row.id == "a5hd").unwrap();
    assert!(tombstone.removed);
    assert_eq!(
        tombstone.text, "Clerk reserves inventory for the order.",
        "its sentence, for Restore"
    );
    // Restore is undoing it
    let restored = restore_text(&deleted, "a5hd").unwrap();
    assert_eq!(restored, delete_rows_text(STORY, &["@5".into()]).unwrap());
    assert!(restore_text(STORY, "a5hd").is_err(), "not removed");
    assert!(
        update_activity_text(&deleted, "a5hd", &Fields::default()).is_err(),
        "a tombstone is not edited"
    );
}

#[test]
fn a_row_key_by_position_never_names_an_activity() {
    let outline = outline_of(STORY).unwrap();
    assert_eq!(row_node(&outline, "@5").unwrap().name, "break");
    // @1 is the activity a2xp: a key by position read before an edit would name another row
    assert!(row_node(&outline, "@1").is_err());
    assert!(delete_rows_text(STORY, &["@1".into()]).is_err());
    assert!(move_row_text(STORY, "@1", false).is_err());
}

#[test]
fn a_time_flow_sorts_its_built_in_periods_and_places_named_ones() {
    let flow = new_story_text("Month End", true, "");
    let flow = add_period_text(&flow, "monthly", "").unwrap();
    let flow = add_period_text(&flow, "daily", "").unwrap();
    let flow = add_period_text(&flow, "yearly", "").unwrap();
    let flow = add_period_text(&flow, "weekly", "").unwrap();
    let flow = add_period_text(&flow, "Fiscal period close", "daily").unwrap();
    let names: Vec<String> = outline_of(&flow)
        .unwrap()
        .children
        .iter()
        .filter_map(|node| node.attr("name").map(str::to_string))
        .collect();
    assert_eq!(names, ["daily", "Fiscal period close", "weekly", "monthly", "yearly"]);
    assert!(add_period_text(&flow, "daily", "").is_err());
    let fields = Fields {
        actors: Some("Accountant".into()),
        action: Some("closes the books".into()),
        ..Fields::default()
    };
    assert!(
        add_activity_text(&flow, "a1aa", "", "", &fields).is_err(),
        "a time flow names the period"
    );
    let flow = add_activity_text(&flow, "a1aa", "", "monthly", &fields).unwrap();
    let rows = story_rows(&outline_of(&flow).unwrap(), "my-site", &|token| token.to_string());
    assert_eq!(rows.iter().find(|row| row.id == "a1aa").unwrap().period, "monthly");
    assert!(remove_period_text(&flow, "monthly").is_err(), "it holds an activity");
    assert!(remove_period_text(&flow, "weekly").is_ok());
    assert!(add_period_text(STORY, "daily", "").is_err(), "only a time flow");
}

#[test]
fn an_alternate_flow_follows_its_activity() {
    let fields = Fields {
        actors: Some("Packer".into()),
        action: Some("asks for a new box".into()),
        ..Fields::default()
    };
    let more = add_alternate_text(STORY, "a7k2", "a3bx", &fields).unwrap();
    assert_eq!(ids(&more), ["a2xp", "a5hd", "a7k2", "a8wn", "a3bx", "break", "a4tc"]);
    let new = add_alternate_text(STORY, "a2xp", "a3bx", &fields).unwrap();
    assert!(new.contains(r#"<alternate after="a2xp">"#));
    assert_eq!(ids(&new)[..3], ["a2xp", "a3bx", "a5hd"]);
    assert!(
        add_alternate_text(STORY, "a8wn", "a3bx", &fields).is_err(),
        "not after an alternate's activity"
    );
}

#[test]
fn a_detail_that_would_loop_is_refused_naming_the_loop() {
    let story = |name: &str| Reference::parse(&format!("my-site:story/{name}")).unwrap();
    let details: HashMap<Reference, Vec<Reference>> = HashMap::from([
        (story("Summary"), vec![story("Fulfil")]),
        (story("Fulfil"), vec![story("Pack"), story("Ship")]),
        (story("Pack"), vec![story("Box")]),
        // a loop of other stories ends the walk there
        (story("Ship"), vec![story("Carrier")]),
        (story("Carrier"), vec![story("Ship")]),
    ]);
    let of = |at: &Reference| details.get(at).cloned().unwrap_or_default();
    // Box detailed by Summary would make Summary → Fulfil → Pack → Box → Summary
    assert_eq!(
        detail_loop(&of, &story("Box"), &story("Summary")).as_deref(),
        Some(
            "my-site:story/Box → my-site:story/Summary → my-site:story/Fulfil → my-site:story/Pack → my-site:story/Box"
        )
    );
    assert!(
        detail_loop(&of, &story("Summary"), &story("Summary")).is_some(),
        "a story its own detail"
    );
    assert_eq!(detail_loop(&of, &story("Box"), &story("Ship")), None);
    assert_eq!(detail_loop(&of, &story("Summary"), &story("Other")), None);
    let set = set_detail_text(STORY, "a2xp", "other:story/Order").unwrap();
    assert!(set.contains(r#"<activity id="a2xp" actors="Customer" detail="other:story/Order">"#));
    let cleared = set_detail_text(STORY, "a7k2", "").unwrap();
    assert!(!cleared.contains("detail="));
}

#[test]
fn a_file_name_is_made_from_its_title() {
    assert_eq!(
        crate::hemp::name_of_title("Fulfil order, then ship"),
        "FulfilOrderThenShip"
    );
    assert_eq!(story_path("FulfilOrder").unwrap(), "story/FulfilOrder.xml");
    assert_eq!(story_path("story/FulfilOrder.xml").unwrap(), "story/FulfilOrder.xml");
    assert!(story_path("../x").is_err());
    let text = new_story_text("Fulfil & Ship", false, "");
    assert_eq!(outline_of(&text).unwrap().attr("title"), Some("Fulfil & Ship"));
}

#[test]
fn a_story_named_by_a_live_link_is_not_deleted() {
    assert!(refuse_named("site:story/Fulfil", &[], &[]).is_ok());
    let naming = vec![
        serde_json::json!({"type": "detail", "from": "site:story/Summary#a1aaa"}),
        serde_json::json!({"type": "designs", "from": "site:outline/Pack#e1aaa"}),
    ];
    let err = refuse_named("site:story/Fulfil", &naming, &["/r/site/src/pack.rs:12".to_string()])
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("site:story/Fulfil is not deleted: 3 links name it")
            && err.contains("site:story/Summary")
            && err.contains("site:outline/Pack")
            && err.contains("/r/site/src/pack.rs:12"),
        "{err}"
    );
}

#[test]
fn an_activity_choice_matches_its_story_title_sentence_or_reference() {
    let choice = crate::hemp::read::activities::ActivityChoice {
        reference: "site:story/Fulfil#a1aaa".into(),
        component: "site".into(),
        story: "story/Fulfil".into(),
        story_title: "Fulfil Order".into(),
        id: "a1aaa".into(),
        sentence: "Packer packs the shipment.".into(),
    };
    let matches = crate::hemp::read::activities::activity_matches;
    assert!(matches(&choice, ""));
    assert!(matches(&choice, "packs"));
    assert!(matches(&choice, "fulfil order"));
    assert!(matches(&choice, "site:story/fulfil#a1aaa"));
    assert!(!matches(&choice, "site:story/fulfil#a1aa"));
    assert!(!matches(&choice, "carrier"));
}
