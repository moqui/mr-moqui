use serde_json::json;

use super::*;

#[test]
fn an_actor_is_not_named_as_another_but_for_capitals_and_spaces_nor_system() {
    let actors = outline_of(
        r#"<actors><actor name="Business Analyst"/><actor name="Clerk" removed="true"/><actor name="Mechanic"/></actors>"#,
    )
    .unwrap();
    let refused = |name: &str, own: Option<&str>| {
        check_actor_name(Some(&actors), name, own)
            .err()
            .map(|err| err.to_string())
            .unwrap_or_default()
    };
    for name in ["mechanic", " Mechanic ", "Mech anic"] {
        assert!(refused(name, None).contains("\"Mechanic\" is there already:"), "{name}");
    }
    assert!(refused("Businessanalyst", Some("Mechanic")).contains("\"Business Analyst\""));
    assert!(refused("clerk", None).contains("\"Clerk\" is there already, removed"));
    for name in ["System", " system"] {
        assert!(refused(name, None).starts_with("System is not an actor"), "{name}");
        assert!(check_actor_name(None, name, None).is_err(), "{name}");
    }
    assert!(!refused(" ", None).is_empty());
    // its own name with other capitals or spaces, and a name of its own
    assert_eq!(refused("Business analyst", Some("BusinessAnalyst")), "");
    assert_eq!(refused("Billing System", None), "");
}

#[test]
fn an_actor_is_added_edited_and_its_delete_refused_while_an_activity_names_it() {
    let actors = add_actor_text(None, "Group Manager", "", "manages a group").unwrap();
    assert!(actors.contains(r#"<actor name="Group Manager"><description>manages a group</description></actor>"#));
    let actors = add_actor_text(Some(&actors), "Billing", "system", "").unwrap();
    assert!(actors.contains(r#"<actor name="Billing" nature="system"/>"#));
    assert!(
        add_actor_text(Some(&actors), "GroupManager", "", "").is_err(),
        "the same id"
    );
    assert!(add_actor_text(Some(&actors), "Robot", "machine", "").is_err());
    let edited = update_actor_text(&actors, "GroupManager", Some("organization"), Some("")).unwrap();
    assert!(
        edited.contains(r#"<actor name="Group Manager" nature="organization">"#),
        "{edited}"
    );
    assert!(!edited.contains("manages a group"));
    assert!(
        actors.contains("\n    <actor name=\"Billing\""),
        "the file's indent: {actors}"
    );
    // refused while used, naming where
    let naming = vec![
        json!({"component": "site", "story": "story/Fulfil"}),
        json!({"component": "site", "story": "story/Fulfil"}),
    ];
    let refused = refuse_used("GroupManager", &naming).unwrap_err().to_string();
    assert!(
        refused.contains("2 activities name it, in site:story/Fulfil"),
        "{refused}"
    );
    assert!(refuse_used("GroupManager", &[]).is_ok());
    // a deleted actor keeps its name, its id
    let deleted = tombstone_text(&actors, "Billing").unwrap();
    assert!(deleted.contains(r#"<actor name="Billing" nature="system" removed="true"/>"#));
    let restored = restore_item_text(&deleted, "Billing").unwrap();
    assert_eq!(restored, actors);
}

#[test]
fn requirements_ideas_and_objectives_are_items_with_tombstones() {
    let text = add_item(
        None,
        "requirements",
        &[],
        None,
        None,
        &item_xml("requirement", "r2k9", &[], "Two checks."),
    )
    .unwrap();
    let text = add_item(
        Some(&text),
        "requirements",
        &[],
        None,
        None,
        &item_xml("idea", "i4mm", &[("status", "incorporated")], "Pack by weight."),
    )
    .unwrap();
    assert!(text.contains(r#"<idea id="i4mm" status="incorporated"><text>Pack by weight.</text></idea>"#));
    let text = update_item_text(&text, "i4mm", Some("Pack by size."), &[("status", Some(""))]).unwrap();
    assert!(
        text.contains(r#"<idea id="i4mm"><text>Pack by size.</text></idea>"#),
        "{text}"
    );
    let deleted = tombstone_text(&text, "r2k9").unwrap();
    assert!(deleted.contains(r#"<requirement id="r2k9" removed="true"><text>Two checks.</text></requirement>"#));
    assert_eq!(restore_item_text(&deleted, "r2k9").unwrap(), text);
    // a general objective with a detailed one under it
    let case = add_item(
        None,
        "business-case",
        &[],
        None,
        None,
        &item_xml("objective", "o1aa", &[("priority", "high")], "Ship fast."),
    )
    .unwrap();
    let case = add_item(
        Some(&case),
        "business-case",
        &[],
        Some("o1aa"),
        None,
        &item_xml("objective", "o2bb", &[], "Pack fast."),
    )
    .unwrap();
    assert!(tombstone_text(&case, "o1aa")
        .unwrap_err()
        .to_string()
        .contains("items under it"));
    let case = tombstone_text(&case, "o2bb").unwrap();
    let case = tombstone_text(&case, "o1aa").unwrap();
    assert!(
        case.contains(r#"<objective id="o1aa" priority="high" removed="true"><text>Ship fast.</text> <objective id="o2bb" removed="true"><text>Pack fast.</text></objective></objective>"#),
        "{case}"
    );
}

#[test]
fn a_narrative_is_set_by_its_title() {
    let case = new_file_text("business-case", &[("title", "Why")]);
    let case = set_narrative_text(&case, "Mission", Some("We ship."), None).unwrap();
    let case = set_narrative_text(&case, "Vision", Some("Everyone ships."), None).unwrap();
    let case = set_narrative_text(&case, "Mission", Some("We ship fast."), Some("Our mission")).unwrap();
    assert!(
        case.contains(r#"<narrative title="Our mission">We ship fast.</narrative>"#),
        "{case}"
    );
    assert!(case.find("Our mission") < case.find("Vision"));
    assert!(set_narrative_text(&case, "Vision", Some("x"), Some("Our mission")).is_err());
}

#[test]
fn a_narrative_renamed_alone_keeps_its_text() {
    let case = new_file_text("business-case", &[("title", "Why")]);
    let case = set_narrative_text(&case, "Mission", Some("We ship & pack."), None).unwrap();
    let renamed = set_narrative_text(&case, "Mission", None, Some("Our mission")).unwrap();
    assert!(
        renamed.contains(r#"<narrative title="Our mission">We ship &amp; pack.</narrative>"#),
        "{renamed}"
    );
    // no text and no new title: nothing changes; a new narrative with no text is made empty
    assert_eq!(
        set_narrative_text(&renamed, "Our mission", None, None).unwrap(),
        renamed
    );
    let made = set_narrative_text(&renamed, "Vision", None, None).unwrap();
    assert!(made.contains(r#"<narrative title="Vision"></narrative>"#), "{made}");
}
