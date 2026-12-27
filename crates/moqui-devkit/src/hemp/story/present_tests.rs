use super::*;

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
    let story = moqui_lib::xml_edit::outline(
        r#"<process-story title="New"><period title="Day"><activity id="b1bbb" was="story/Old#a1aaa"/></period>
            <activity id="a1ccc" was="story/Old#a1aaa"/></process-story>"#,
    )
    .unwrap();
    let mut present = Present::default();
    present.add_outline(&Reference::parse("my-site:story/New").unwrap(), &story);
    assert_eq!(present.of("my-site:story/Old#a1aaa"), Some("my-site:story/New#b1bbb"));
}
