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

//! The Existing System's operations on an analysis file's text (plans/archive/Dev-HEMP.md §7.1).

use super::*;

const PICK: &str = "screen:component://upstream/screen/Pick.xml";

fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

#[test]
fn the_first_description_makes_the_file_named_for_its_story() {
    let text = add_analysis_text(
        None,
        "story/Fulfil",
        "n1aaa",
        Kind::Overlap,
        "Open Pick & pack.",
        &ids(&["a1aaa", "a2aaa"]),
        &ids(&[PICK]),
    )
    .unwrap();
    assert!(text.contains(r#"<analysis story="story/Fulfil""#), "{text}");
    // an element a line, in the file's indent
    assert!(
        text.contains(
            r#"
    <overlap id="n1aaa">
        <text>Open Pick &amp; pack.</text>
        <link type="analysed" ref="story/Fulfil#a1aaa"/>
        <link type="analysed" ref="story/Fulfil#a2aaa"/>
        <link type="existing" artifact="screen:component://upstream/screen/Pick.xml"/>
    </overlap>
"#
        ),
        "{text}"
    );
    let text = add_analysis_text(
        Some(&text),
        "story/Fulfil",
        "n2aaa",
        Kind::NoSystem,
        "The carrier signs on paper.",
        &ids(&["a3aaa"]),
        &[],
    )
    .unwrap();
    assert!(
        text.contains(r#"<gap id="n2aaa" kind="no-system-interaction">"#),
        "{text}"
    );
    let items = analysis_items(&outline_of(&text).unwrap(), "site");
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].kind, Kind::Overlap);
    assert_eq!(
        items[0].activities,
        ids(&["site:story/Fulfil#a1aaa", "site:story/Fulfil#a2aaa"])
    );
    assert_eq!(items[0].existing, ids(&[PICK]));
    assert_eq!(items[1].kind, Kind::NoSystem);
    assert_eq!(items[1].text, "The carrier signs on paper.");
}

#[test]
fn a_description_is_refused_without_activities_and_a_gap_names_no_upstream_artifact() {
    let refused = |kind, activities: &[&str], existing: &[&str]| {
        add_analysis_text(
            None,
            "story/Fulfil",
            "n1aaa",
            kind,
            "",
            &ids(activities),
            &ids(existing),
        )
        .unwrap_err()
        .to_string()
    };
    assert!(refused(Kind::Gap, &[], &[]).contains("select the activities"));
    assert!(refused(Kind::Gap, &["a1aaa"], &[PICK]).contains("only an overlap names upstream"));
    // the registry's kinds for an overlap's upstream artifact: never an entity
    assert!(refused(Kind::Partial, &["a1aaa"], &["entity:mantle.order.OrderHeader"]).contains("existing"));
    assert!(Kind::parse("nearly").is_err());
    assert_eq!(Kind::parse("partial-overlap").unwrap(), Kind::Partial);
}

#[test]
fn a_description_changes_its_kind_text_and_activities() {
    let text = add_analysis_text(
        None,
        "story/Fulfil",
        "n1aaa",
        Kind::Overlap,
        "Open Pick.",
        &ids(&["a1aaa"]),
        &ids(&[PICK]),
    )
    .unwrap();
    let update = |text: &str, kind, body: Option<&str>, activities: Option<&[String]>| {
        update_analysis_text(text, "site", "story/Fulfil", "n1aaa", kind, body, activities).unwrap()
    };
    // a partial overlap is an attribute of the overlap; a full one its default, not written
    let partial = update(&text, Some(Kind::Partial), None, None);
    assert!(
        partial.contains(r#"<overlap id="n1aaa" extent="partial">"#),
        "{partial}"
    );
    assert_eq!(update(&partial, Some(Kind::Overlap), None, None), text);
    // made a gap: its text and activities kept, its upstream screen gone
    let gap = update(&text, Some(Kind::Gap), None, None);
    assert!(
        gap.contains(
            r#"
    <gap id="n1aaa">
        <text>Open Pick.</text>
        <link type="analysed" ref="story/Fulfil#a1aaa"/>
    </gap>
</analysis>"#
        ),
        "{gap}"
    );
    let none = update(&gap, Some(Kind::NoSystem), Some("On paper."), None);
    assert!(
        none.contains("<gap id=\"n1aaa\" kind=\"no-system-interaction\">\n        <text>On paper.</text>"),
        "{none}"
    );
    // the activities set exactly: a1 out, a2 and a3 in
    let moved = update(&text, None, None, Some(&ids(&["a2aaa", "a3aaa"])));
    let items = analysis_items(&outline_of(&moved).unwrap(), "site");
    assert_eq!(
        items[0].activities,
        ids(&["site:story/Fulfil#a2aaa", "site:story/Fulfil#a3aaa"])
    );
    assert_eq!(items[0].existing, ids(&[PICK]));
    assert!(
        update_analysis_text(&text, "site", "story/Fulfil", "n1aaa", None, None, Some(&[]))
            .unwrap_err()
            .to_string()
            .contains("delete it instead")
    );
    // a tombstone is not changed
    let removed = super::super::items::tombstone_text(&text, "n1aaa").unwrap();
    assert!(
        update_analysis_text(&removed, "site", "story/Fulfil", "n1aaa", None, Some("x"), None)
            .unwrap_err()
            .to_string()
            .contains("restore it first")
    );
    assert!(analysis_items(&outline_of(&removed).unwrap(), "site")[0].removed);
}

#[test]
fn an_edit_keeps_a_link_to_another_story_and_checks_only_what_it_adds() {
    // a1 is this story's; a2 moved to another component's story since, and its link was rewritten there
    let text = add_analysis_text(
        None,
        "story/Fulfil",
        "n1aaa",
        Kind::Gap,
        "Packing.",
        &ids(&["a1aaa"]),
        &[],
    )
    .unwrap();
    let text = add_link_text(
        &text,
        "site",
        Some("n1aaa"),
        "analysed",
        &LinkTarget::Ref("base:story/Returns#a2aaa".into()),
    )
    .unwrap();
    assert_eq!(
        analysed_ids(&text, "site", "story/Fulfil", "n1aaa").unwrap(),
        ["a1aaa".to_string()].into_iter().collect()
    );
    let edited = update_analysis_text(
        &text,
        "site",
        "story/Fulfil",
        "n1aaa",
        None,
        None,
        Some(&ids(&["a3aaa"])),
    )
    .unwrap();
    assert_eq!(
        analysis_items(&outline_of(&edited).unwrap(), "site")[0].activities,
        ids(&["base:story/Returns#a2aaa", "site:story/Fulfil#a3aaa"])
    );
    // what an edit adds must be a live activity of the story; what it keeps need not be any more
    let live: HashSet<String> = ["a3aaa".to_string()].into_iter().collect();
    assert!(check_activities(&live, &[], "story/Fulfil").is_ok());
    assert!(check_activities(&live, &ids(&["a4aaa"]), "story/Fulfil")
        .unwrap_err()
        .to_string()
        .contains("no activity a4aaa"));
}
