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

//! The Implementation Review on texts (plans/archive/Dev-HEMP.md §7.5): the activities a round reviews, rounds, marks
//! and acceptance.

use std::collections::HashMap;

use super::*;
use crate::hemp::read::story_rows;

/// Stories in memory, by component and path, read as rows.
fn rows_in(stories: &[(&str, &str, &str)]) -> impl Fn(&str, &str) -> Option<Vec<Row>> {
    let stories: HashMap<(String, String), String> = stories
        .iter()
        .map(|(component, path, text)| ((component.to_string(), path.to_string()), text.to_string()))
        .collect();
    move |component: &str, path: &str| {
        let text = stories.get(&(component.to_string(), path.to_string()))?;
        let outline = outline_of(text).ok()?;
        Some(story_rows(&outline, component, &|token| token.to_string()))
    }
}

#[test]
fn a_round_reviews_the_activities_of_the_story_and_its_detailed_stories() {
    let rows_of = rows_in(&[
        (
            "site",
            "story/Summary.xml",
            r#"<process-story title="Summary">
    <activity id="a1aaa" actors="Customer" detail="story/Fulfil"><action>buys goods</action></activity>
    <activity id="a2aaa" actors="Clerk" detail="base:story/Returns"><action>takes returns</action></activity>
    <activity id="a3aaa" actors="Clerk" detail="story/Gone"><action>does what is not written yet</action></activity>
    <activity id="a4aaa" actors="Clerk" removed="true"><action>was deleted</action></activity>
    <activity id="a5aaa" actors="Clerk" detail="story/Fulfil"><action>buys again, the same story</action></activity>
</process-story>"#,
        ),
        (
            "site",
            "story/Fulfil.xml",
            r#"<process-story title="Fulfil">
    <activity id="a1fff" actors="Customer"><action>places an order</action></activity>
    <activity id="a2fff" actors="Packer" detail="story/Summary"><action>loops back</action></activity>
</process-story>"#,
        ),
        (
            "base",
            "story/Returns.xml",
            r#"<process-story title="Returns"><activity id="a1rrr" actors="Clerk"><action>receives it</action></activity></process-story>"#,
        ),
    ]);
    assert_eq!(
        reviewed_activities(&rows_of, "site", "story/Summary.xml"),
        [
            // Fulfil in place of a1aaa, its loop back to Summary left out
            "site:story/Fulfil#a1fff",
            // another component's detailed story
            "base:story/Returns#a1rrr",
            // a detailed story that is not there: the activity itself
            "site:story/Summary#a3aaa",
        ]
    );
}

const STORY: &str = "story/Fulfil";

fn items(ids: &[(&str, &str)]) -> Vec<(String, String)> {
    ids.iter()
        .map(|(id, activity)| (id.to_string(), activity.to_string()))
        .collect()
}

#[test]
fn a_review_is_made_by_its_first_round_and_a_later_round_is_added_to_it() {
    let first = add_round_text(
        None,
        STORY,
        "2026-12-05T10:00:00Z",
        "john.doe",
        "abc123",
        &items(&[("v1aaa", "story/Fulfil#a1fff"), ("v2aaa", "base:story/Returns#a1rrr")]),
    )
    .unwrap();
    assert!(
        first.contains(
            r#"<implementation-review story="story/Fulfil" xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance" xsi:noNamespaceSchemaLocation="http://moqui.org/xsd/mr-hemp.xsd">
    <round started="2026-12-05T10:00:00Z" started-by="john.doe" commit="abc123">
        <item id="v1aaa"><link type="reviews" ref="story/Fulfil#a1fff"/></item>
        <item id="v2aaa"><link type="reviews" ref="base:story/Returns#a1rrr"/></item>
    </round>
</implementation-review>"#
        ),
        "{first}"
    );
    // a round with no commit (a root that is no git repository) leaves the attribute out
    let second = add_round_text(
        Some(&first),
        STORY,
        "2026-12-06T10:00:00Z",
        "joe",
        "",
        &items(&[("v3aaa", "story/Fulfil#a1fff")]),
    )
    .unwrap();
    let outline = outline_of(&second).unwrap();
    assert_eq!(rounds(&outline).len(), 2);
    assert_eq!(rounds(&outline)[1].attr("commit"), None);
    assert!(second.starts_with(&first[..first.find("</implementation-review>").unwrap()]));
    assert!(add_round_text(Some(&first), STORY, "t", "u", "", &[]).is_err());
    assert!(add_round_text(Some("<process-story/>"), STORY, "t", "u", "", &items(&[("v4aaa", "x")])).is_err());
}

#[test]
fn marks_record_who_and_when_and_go_on_the_current_round_only() {
    let text = add_round_text(
        None,
        STORY,
        "t0",
        "john",
        "",
        &items(&[("v1aaa", "story/Fulfil#a1fff")]),
    )
    .unwrap();
    let marked = mark_text(&text, "v1aaa", Some("supported"), "ba", "t1", Some("works as written")).unwrap();
    assert!(
        marked.contains(
            r#"<item id="v1aaa" support="supported" support-by="ba" support-date="t1"><link type="reviews" ref="story/Fulfil#a1fff"/> <text>works as written</text></item>"#
        ),
        "{marked}"
    );
    assert!(mark_text(&text, "v1aaa", Some("done"), "ba", "t1", None)
        .unwrap_err()
        .to_string()
        .contains("done is no mark"));
    assert!(mark_text(&text, "v9zzz", Some("supported"), "ba", "t1", None).is_err());
    // the Expert User accepts what was marked supported or not applicable, never an unmarked one
    assert!(accept_text(&text, "v1aaa", Some(true), "eu", "t2")
        .unwrap_err()
        .to_string()
        .contains("not marked"));
    let accepted = accept_text(&marked, "v1aaa", Some(true), "eu", "t2").unwrap();
    assert!(
        accepted.contains(r#"support-date="t1" accepted="true" accepted-by="eu" accepted-date="t2">"#),
        "{accepted}"
    );
    let rejected = accept_text(&accepted, "v1aaa", Some(false), "eu", "t3").unwrap();
    assert!(
        rejected.contains(r#"accepted="false" accepted-by="eu" accepted-date="t3""#),
        "{rejected}"
    );
    assert_eq!(accept_text(&accepted, "v1aaa", None, "eu", "t3").unwrap(), marked);
    // marked not supported, the acceptance goes with the handed-off mark; taken off, the who and when go too
    let not = mark_text(&accepted, "v1aaa", Some("not-supported"), "ba", "t4", None).unwrap();
    assert!(
        not.contains(r#"<item id="v1aaa" support="not-supported" support-by="ba" support-date="t4">"#),
        "{not}"
    );
    assert!(!not.contains("accepted"), "{not}");
    let cleared = mark_text(&not, "v1aaa", Some(""), "ba", "t5", Some("")).unwrap();
    assert!(cleared.contains("<item id=\"v1aaa\">"), "{cleared}");
    assert!(!cleared.contains("<text>"), "{cleared}");
    // "Condition not met" is not applicable, which may be accepted
    let na = mark_text(&text, "v1aaa", Some("not-applicable"), "ba", "t1", None).unwrap();
    assert!(accept_text(&na, "v1aaa", Some(true), "eu", "t2").is_ok());
    // any change of the mark takes the acceptance off, supported to not applicable too
    let changed = mark_text(&accepted, "v1aaa", Some("not-applicable"), "ba2", "t9", None).unwrap();
    assert!(
        changed.contains(r#"support="not-applicable" support-by="ba2" support-date="t9">"#)
            && !changed.contains("accepted"),
        "{changed}"
    );
    // the same mark again, or none given, with a note: who marked it and when, and the acceptance, stay
    let noted = mark_text(
        &accepted,
        "v1aaa",
        Some("supported"),
        "ba2",
        "t9",
        Some("checked again"),
    )
    .unwrap();
    assert!(
        noted.contains(r#"support-by="ba" support-date="t1" accepted="true""#) && noted.contains("checked again"),
        "{noted}"
    );
    assert_eq!(
        mark_text(&accepted, "v1aaa", None, "ba2", "t9", Some("checked again")).unwrap(),
        noted
    );
    assert_eq!(
        mark_text(&accepted, "v1aaa", None, "ba2", "t9", None).unwrap(),
        accepted
    );
    // a later round: the earlier round's item is refused, the new one marked
    let later = add_round_text(
        Some(&marked),
        STORY,
        "t6",
        "john",
        "",
        &items(&[("v2aaa", "story/Fulfil#a1fff")]),
    )
    .unwrap();
    assert!(mark_text(&later, "v1aaa", Some("supported"), "ba", "t7", None)
        .unwrap_err()
        .to_string()
        .contains("of an earlier round"));
    assert!(mark_text(&later, "v2aaa", Some("supported"), "ba", "t7", None).is_ok());
    // a tombstone keeps its marks and is not marked again
    let removed = crate::hemp::items::tombstone_text(&marked, "v1aaa").unwrap();
    assert!(
        removed.contains(r#"support="supported" support-by="ba" support-date="t1" removed="true""#),
        "{removed}"
    );
    assert!(mark_text(&removed, "v1aaa", Some("not-supported"), "ba", "t8", None)
        .unwrap_err()
        .to_string()
        .contains("is removed"));
    assert!(mark_text(
        "<implementation-review story=\"story/F\"/>",
        "v1aaa",
        Some("supported"),
        "ba",
        "t",
        None
    )
    .unwrap_err()
    .to_string()
    .contains("no round yet"));
}

#[test]
fn a_time_is_written_in_utc_to_the_second() {
    assert_eq!(iso_of(0), "1970-01-01T00:00:00Z");
    assert_eq!(iso_of(951_868_799), "2000-02-29T23:59:59Z");
    assert_eq!(iso_of(1_796_479_402), "2026-12-05T14:03:22Z");
}

#[test]
fn the_filters_pass_by_mark_acceptance_and_text() {
    let row = json!({"support": "supported", "accepted": "", "activityText": "Packer packs it.", "note": ""});
    assert!(passes(&row, "", "", false, ""));
    assert!(passes(&row, "supported", "open", false, "PACKS"));
    assert!(!passes(&row, "unmarked", "", false, ""));
    assert!(!passes(&row, "", "accepted", false, ""));
    assert!(!passes(&row, "", "", false, "ships"));
    // only those whose activity is changed since
    assert!(!passes(&row, "", "", true, ""));
    let row = json!({"support": "", "accepted": "", "activityText": "Packer packs it.", "note": "", "changed": 1});
    assert!(passes(&row, "", "", true, ""));
}
