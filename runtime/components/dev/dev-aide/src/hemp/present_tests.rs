use super::*;
use crate::overview::{Activity, Item, Outline, Story};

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
