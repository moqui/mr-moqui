use super::*;
use crate::overview::{Activity, Item, Outline, Story};

#[test]
fn a_reference_is_resolved_by_what_was_there_only_when_nothing_is() {
    let mut present = Present::default();
    present.add(
        "my-site",
        "my-site:story/New",
        "story/Old other:story/Whole",
        [("a1aaa", "story/Part#a9aaa"), ("a2aaa", "")],
    );
    present.add("my-site", "my-site:story/Old", "", [("a2aaa", "")]);
    let of = |reference: &str| present.of(reference);
    assert_eq!(of("my-site:story/Old#a1aaa"), Some("my-site:story/New#a1aaa"));
    assert_eq!(of("other:story/Whole#a2aaa"), Some("my-site:story/New#a2aaa"));
    assert_eq!(of("other:story/Whole"), Some("my-site:story/New"));
    assert_eq!(of("my-site:story/Part#a9aaa"), Some("my-site:story/New#a1aaa"));
    // a story made since at the old name is what a link to it means
    assert_eq!(of("my-site:story/Old"), None);
    assert_eq!(of("my-site:story/Old#a2aaa"), None);
    assert_eq!(of("my-site:story/New#a1aaa"), None);
    assert_eq!(of("my-site:story/None#a1aaa"), None);
}

#[test]
fn an_earlier_reference_of_two_activities_is_the_firsts() {
    let story = crate::hemp::outline_of(
        r#"<process-story title="New"><period title="Day"><activity id="b1bbb" was="story/Old#a1aaa"/></period>
            <activity id="a1ccc" was="story/Old#a1aaa"/></process-story>"#,
    )
    .unwrap();
    let mut present = Present::default();
    present.add_outline(&Reference::parse("my-site:story/New").unwrap(), &story);
    assert_eq!(present.of("my-site:story/Old#a1aaa"), Some("my-site:story/New#b1bbb"));
}

#[test]
fn the_links_of_every_set_name_the_present_references() {
    let old = "up:story/Old#a1aaa".to_string();
    let new = "up:story/New#a1aaa";
    let mut sets = [
        HempSet {
            component: "my-site".into(),
            stories: vec![Story {
                reference: "my-site:story/Main".into(),
                activities: vec![Activity {
                    detail: Some("up:story/Old".into()),
                    ..Activity::default()
                }],
                ..Story::default()
            }],
            outlines: vec![Outline {
                activities: vec![old.clone()],
                pins: vec![(old.clone(), "00000000".into())],
                ..Outline::default()
            }],
            statements: vec![Item {
                activities: vec![old],
                ..Item::default()
            }],
            ..HempSet::default()
        },
        HempSet {
            component: "up".into(),
            stories: vec![Story {
                reference: "up:story/New".into(),
                was: "story/Old".into(),
                known: vec![("a1aaa".into(), String::new())],
                ..Story::default()
            }],
            ..HempSet::default()
        },
    ];
    resolve(&mut sets);
    let site = &sets[0];
    assert_eq!(site.stories[0].activities[0].detail.as_deref(), Some("up:story/New"));
    assert_eq!(site.outlines[0].activities, [new]);
    assert_eq!(site.outlines[0].pins, [(new.to_string(), "00000000".to_string())]);
    assert_eq!(site.statements[0].activities, [new]);
}
