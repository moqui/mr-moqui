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

//! The derived state's rules (plans/archive/Dev-HEMP.md §3.6) on two sets written to a scratch directory and read as
//! the Overview and the story rows read them (`crate::overview::read_set`): a site with an analysis, and an upstream
//! component with none, whose story a high-level activity of the site details.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::*;
use crate::overview::read_set;

struct Scratch(PathBuf);

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const HEAD: &str = r#"<?xml version="1.0" encoding="UTF-8"?>"#;

/// The site's story: one activity for each rule.
const MAIN: &str = r#"<process-story title="Main">
    <activity id="a1aaa" actors="Clerk"><action>records the order</action></activity>
    <activity id="a2aaa" actors="Clerk"><action>picks the order</action></activity>
    <activity id="a3aaa" actors="Clerk"><action>weighs the order</action></activity>
    <activity id="a4aaa" actors="Clerk"><action>packs the order</action></activity>
    <activity id="a5aaa" actors="Clerk"><action>labels the order</action></activity>
    <activity id="a6aaa" actors="Clerk"><action>ships the order</action></activity>
    <activity id="a7aaa" actors="Clerk"><action>tracks the order</action></activity>
    <activity id="a8aaa" actors="Clerk"><action>bills the order</action></activity>
    <activity id="a9aaa" actors="Clerk"><action>closes the order</action></activity>
    <activity id="a0aaa" actors="Clerk"><action>files the paper copy</action></activity>
    <activity id="b1aaa" actors="Clerk"><action>sends the invoice</action></activity>
    <activity id="r1aaa" actors="Clerk"><action>reviews the order</action></activity>
    <activity id="r2aaa" actors="Clerk"><action>approves the order</action></activity>
    <activity id="r3aaa" actors="Clerk"><action>returns the order</action></activity>
    <activity id="r4aaa" actors="Clerk"><action>refunds the order</action></activity>
    <activity id="h1aaa" actors="Clerk" detail="st-up:story/Pack"><action>packs upstream</action></activity>
    <activity id="h2aaa" actors="Clerk" detail="st-none:story/Elsewhere"><action>goes elsewhere</action></activity>
    <activity id="h3aaa" actors="Clerk" detail="story/Missing"><action>goes nowhere</action></activity>
    <activity id="x1aaa" actors="Clerk" removed="true"><action>was deleted</action></activity>
</process-story>"#;

/// A story that details back to Main: a loop arrived by a merge.
const LOOP: &str = r#"<process-story title="Loop">
    <activity id="l1aaa" actors="Clerk" detail="story/Main"><action>loops back</action></activity>
</process-story>"#;

const ANALYSIS: &str = r#"<analysis story="story/Main">
    <overlap id="n1aaa"><text>The pick screen.</text><link type="analysed" ref="story/Main#a2aaa"/>
        <link type="existing" artifact="screen:component://st-up/screen/Pick.xml"/></overlap>
    <overlap id="n2aaa"><link type="analysed" ref="story/Main#a3aaa"/>
        <link type="existing" artifact="screen:component://st-up/screen/Gone.xml"/></overlap>
    <overlap id="n3aaa" extent="partial"><link type="analysed" ref="story/Main#a4aaa"/></overlap>
    <gap id="n4aaa"><link type="analysed" ref="story/Main#a4aaa"/>
        <link type="analysed" ref="story/Main#a5aaa"/><link type="analysed" ref="story/Main#a6aaa"/>
        <link type="analysed" ref="story/Main#a7aaa"/><link type="analysed" ref="story/Main#a8aaa"/>
        <link type="analysed" ref="story/Main#a9aaa"/><link type="analysed" ref="story/Main#b1aaa"/>
        <link type="analysed" ref="story/Main#r1aaa"/><link type="analysed" ref="story/Main#r2aaa"/>
        <link type="analysed" ref="story/Main#r3aaa"/><link type="analysed" ref="story/Main#r4aaa"/></gap>
    <gap id="n5aaa" kind="no-system-interaction"><text>On paper.</text><link type="analysed" ref="story/Main#a0aaa"/></gap>
    <gap id="n6aaa" removed="true"><link type="analysed" ref="story/Main#a1aaa"/></gap>
</analysis>"#;

/// Designs: a5 by an outline with no screen yet, a6 by one finished, a7 by one that is only a prototype, a9 by an
/// element whose optional links name a form and a code file, a8 only by a data statement.
const OUTLINES: [(&str, &str); 4] = [
    (
        "outline/Label.xml",
        r#"<screen-outline title="Label"><section id="s1aaa"><element id="e1aaa">
        <link type="designs" ref="story/Main#a5aaa"/></element></section></screen-outline>"#,
    ),
    (
        "outline/Ship.xml",
        r#"<screen-outline title="Ship"><link type="implements" artifact="screen:component://st-site/screen/Ship.xml"/>
        <section id="s1aaa"><element id="e1aaa"><link type="designs" ref="story/Main#a6aaa"/></element></section></screen-outline>"#,
    ),
    (
        "outline/Track.xml",
        r#"<screen-outline title="Track"><link type="prototype" artifact="screen:component://st-site/screen/Track.xml"/>
        <section id="s1aaa"><element id="e1aaa"><link type="designs" ref="story/Main#a7aaa"/>
        <link type="designs" ref="st-up:story/Pack#p2aaa"/></element></section></screen-outline>"#,
    ),
    (
        "outline/Close.xml",
        r#"<screen-outline title="Close"><section id="s1aaa"><element id="e1aaa">
        <link type="designs" ref="story/Main#a9aaa"/>
        <link type="implements" artifact="form:component://st-site/screen/Close.xml#CloseForm"/>
        <link type="code" file="src/close.rs"/></element></section></screen-outline>"#,
    ),
];

const OTHERS: [(&str, &str); 5] = [
    (
        "data-statement/Bill.xml",
        r#"<data-concept title="Bill"><statement id="d1aaa"><text>A bill has a total.</text>
        <link type="designs" ref="story/Main#a8aaa"/>
        <link type="implements" artifact="entity:st.Bill"/></statement></data-concept>"#,
    ),
    (
        "process/Invoice.xml",
        r#"<process-outline title="Invoice"><link type="designs" ref="story/Main#b1aaa"/>
        <link type="implements" artifact="service:st.Invoice.send#Invoice"/></process-outline>"#,
    ),
    (
        "interface/Invoice.xml",
        r#"<system-interface title="Invoice"><link type="designs" ref="story/Main#b1aaa"/></system-interface>"#,
    ),
    (
        "review/Main.xml",
        r#"<implementation-review story="story/Main">
        <round started="2026-12-01"><item id="v1aaa" support="supported"><link type="reviews" ref="story/Main#r1aaa"/></item>
            <item id="v2aaa" support="supported" accepted="1"><link type="reviews" ref="story/Main#r2aaa"/></item>
            <item id="v3aaa" support="supported" accepted="true"><link type="reviews" ref="story/Main#r3aaa"/></item></round>
        <round started="2026-12-04"><item id="v4aaa" support="not-supported"><link type="reviews" ref="story/Main#r3aaa"/></item>
            <item id="v5aaa" support="not-applicable"><link type="reviews" ref="story/Main#r4aaa"/></item></round>
        </implementation-review>"#,
    ),
    ("story/Loop.xml", LOOP),
];

/// The upstream component's story, with no analysis: its activities are gaps, the second designed by the site.
const PACK: &str = r#"<process-story title="Pack">
    <activity id="p1aaa" actors="Packer"><action>packs the box</action></activity>
    <activity id="p2aaa" actors="Packer"><action>seals the box</action></activity>
</process-story>"#;

fn write(dir: &std::path::Path, path: &str, text: &str) {
    let file = dir.join("hemp").join(path);
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(file, format!("{HEAD}\n{text}\n")).unwrap();
}

/// The two sets, read; the scratch directory goes when the guard drops.
fn sets(label: &str) -> (Scratch, Vec<HempSet>) {
    let base = std::env::temp_dir().join(format!("dev-aide-state-{label}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let site = base.join("st-site");
    write(&site, "story/Main.xml", MAIN);
    write(&site, "analysis/Main.xml", ANALYSIS);
    for (path, text) in OUTLINES.iter().chain(OTHERS.iter()) {
        write(&site, path, text);
    }
    // a tag in a screen of the site is never read by the state
    std::fs::create_dir_all(site.join("screen")).unwrap();
    std::fs::write(
        site.join("screen/Close.xml"),
        "<!-- hemp: st-site:outline/Close -->\n<screen/>\n",
    )
    .unwrap();
    let upstream = base.join("st-up");
    write(&upstream, "story/Pack.xml", PACK);
    let read = vec![read_set("st-site", &site), read_set("st-up", &upstream)];
    (Scratch(base), read)
}

/// The index of the test: what is there of what the files name.
fn indexed() -> BTreeSet<String> {
    [
        "screen:component://st-up/screen/Pick.xml",
        "screen:component://st-site/screen/Ship.xml",
        "screen:component://st-site/screen/Track.xml",
        "form:component://st-site/screen/Close.xml#CloseForm",
        "service:st.Invoice.send#Invoice",
    ]
    .into_iter()
    .map(str::to_string)
    .collect()
}

fn site(id: &str) -> String {
    format!("st-site:story/Main#{id}")
}

#[test]
fn each_row_of_the_table_is_derived_from_the_analysis_the_designs_and_the_review() {
    let (_scratch, sets) = sets("rows");
    let index = indexed();
    let states = States::new(&sets, Some(&index));
    let of = |id: &str| states.of(&site(id));
    // the deleted item does not analyse a1, and the site has an analysis: not analysed, not a gap
    assert_eq!(of("a1aaa"), State::NotAnalysed);
    assert_eq!(of("a2aaa"), State::Overlap);
    // its upstream screen is gone from the index
    assert_eq!(of("a3aaa"), State::OverlapBroken);
    // a partial overlap and a gap of one activity: the partial overlap
    assert_eq!(of("a4aaa"), State::PartialOverlap);
    assert_eq!(states.analysis(&site("a4aaa")), Some((Analysed::Partial, false)));
    assert_eq!(of("a5aaa"), State::Designed);
    assert_eq!(of("a6aaa"), State::Implemented);
    // a prototype is not an implementation
    assert_eq!(of("a7aaa"), State::Designed);
    // a data statement alone does not design it, even with its entity made
    assert_eq!(of("a8aaa"), State::Gap);
    assert_eq!(of("a0aaa"), State::NoSystemInteraction);
    // a process outline built and an interface not: each design that names it has to be built
    assert_eq!(of("b1aaa"), State::Designed);
    // the review: the newest item of an activity; accepted is an xs:boolean, "1" as well as "true"
    assert_eq!(of("r1aaa"), State::Supported);
    assert_eq!(of("r2aaa"), State::Accepted);
    assert_eq!(of("r3aaa"), State::NotSupported);
    assert_eq!(of("r4aaa"), State::NotApplicable);
    // the upstream component has no analysis: its activities are gaps, the one the site's outline names designed
    assert_eq!(states.of("st-up:story/Pack#p1aaa"), State::Gap);
    assert_eq!(states.of("st-up:story/Pack#p2aaa"), State::Designed);
}

/// An activity reviewed in two files (a summary story's round reviews its detailed stories' activities): the item of
/// the round that started last decides, whatever the files' names; two rounds of one start, the later in file order.
#[test]
fn the_newest_mark_is_of_the_round_that_started_last_not_of_the_last_file() {
    let base = std::env::temp_dir().join(format!("dev-aide-state-two-reviews-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&base);
    let _scratch = Scratch(base.clone());
    let dir = base.join("st-site");
    write(&dir, "story/Main.xml", MAIN);
    // Main's own review, read after Aaa's by name, started first
    write(
        &dir,
        "review/Main.xml",
        r#"<implementation-review story="story/Main">
        <round started="2026-12-01T09:00:00Z"><item id="v1aaa" support="not-supported"><link type="reviews" ref="story/Main#r1aaa"/></item>
            <item id="v2aaa" support="supported" accepted="true"><link type="reviews" ref="story/Main#r2aaa"/></item></round>
        <round started="2026-12-03T09:00:00Z"><item id="v3aaa" support="supported"><link type="reviews" ref="story/Main#r3aaa"/></item>
            <item id="v4aaa" support="not-applicable"><link type="reviews" ref="story/Main#r3aaa"/></item></round>
        </implementation-review>"#,
    );
    // a summary story's review, which also reviews Main's activities, started later
    write(
        &dir,
        "review/Aaa.xml",
        r#"<implementation-review story="story/Aaa">
        <round started="2026-12-02T09:00:00Z"><item id="v1bbb" support="supported" accepted="true"><link type="reviews" ref="story/Main#r1aaa"/></item>
            <item id="v2bbb" support="not-supported"><link type="reviews" ref="story/Main#r2aaa"/></item></round>
        <round started="2026-12-03T09:00:00Z"><item id="v3bbb" support="not-supported"><link type="reviews" ref="story/Main#r3aaa"/></item></round>
        </implementation-review>"#,
    );
    let sets = vec![read_set("st-site", &dir)];
    let states = States::new(&sets, None);
    assert_eq!(states.of(&site("r1aaa")), State::Accepted);
    assert_eq!(states.of(&site("r2aaa")), State::NotSupported);
    // three items of one start: Main's file is read after Aaa's, and its last item is the later
    assert_eq!(states.of(&site("r3aaa")), State::NotApplicable);
}

#[test]
fn optional_links_and_tags_never_change_a_state() {
    let (_scratch, sets) = sets("optional");
    let index = indexed();
    let states = States::new(&sets, Some(&index));
    // its element's form is built and named, a code file named, the screen tagged: still only designed, since the
    // outline names no screen it became
    assert_eq!(states.of(&site("a9aaa")), State::Designed);
    assert!(!States::ids(&sets).contains("form:component://st-site/screen/Close.xml#CloseForm"));
}

#[test]
fn a_high_level_activity_has_the_least_state_of_its_detailed_story() {
    let (_scratch, sets) = sets("detail");
    let index = indexed();
    let states = States::new(&sets, Some(&index));
    // Pack's are a gap and a designed one: the least is the gap
    assert_eq!(states.of(&site("h1aaa")), State::Gap);
    // its component is not loaded, and a story that is not there
    assert_eq!(states.of(&site("h2aaa")), State::Unknown);
    assert_eq!(states.of(&site("h3aaa")), State::Unknown);
    // a loop back to Main ends at the visited story; Main's least is the unknown of h2
    assert_eq!(states.of("st-site:story/Loop#l1aaa"), State::Unknown);
    // without the upstream set loaded, its story is unknown
    let alone = States::new(&sets[..1], Some(&index));
    assert_eq!(alone.of(&site("h1aaa")), State::Unknown);
    assert!(
        State::Unknown < State::NotAnalysed && State::Gap < State::Designed && State::Designed < State::Implemented
    );
}

#[test]
fn without_the_index_nothing_built_is_verified_and_a_link_counts_as_written() {
    let (_scratch, sets) = sets("unindexed");
    let states = States::new(&sets, None);
    assert_eq!(states.of(&site("a3aaa")), State::Overlap);
    assert_eq!(states.of(&site("a6aaa")), State::Implemented);
    assert_eq!(states.of(&site("a7aaa")), State::Designed);
    // the process outline's interface still names no implementation
    assert_eq!(states.of(&site("b1aaa")), State::Designed);
}

/// A set built in memory: its stories, each `(name, [(id, detail)])`, and its overlaps, each an activity reference.
/// A story of [`built`]: its name and its activities, each an id and the detailed story it names.
type StorySpec<'a> = (&'a str, &'a [(&'a str, Option<&'a str>)]);

fn built(component: &str, stories: &[StorySpec<'_>], overlaps: &[&str]) -> HempSet {
    use crate::overview::{Item, Story};
    HempSet {
        component: component.to_string(),
        present: true,
        stories: stories
            .iter()
            .map(|(name, activities)| {
                let reference = format!("{component}:story/{name}");
                Story {
                    activities: activities
                        .iter()
                        .map(|(id, detail)| Activity {
                            reference: format!("{reference}#{id}"),
                            actors: Vec::new(),
                            detail: detail.map(str::to_string),
                            ..Activity::default()
                        })
                        .collect(),
                    reference,
                    ..Story::default()
                }
            })
            .collect(),
        analysis: vec![(
            Analysed::Overlap,
            Item {
                activities: overlaps.iter().map(|reference| (*reference).to_string()).collect(),
                ..Item::default()
            },
        )],
        ..HempSet::default()
    }
}

#[test]
fn a_story_read_from_its_rows_is_the_story_the_set_reads() {
    let (_scratch, sets) = sets("rows-story");
    let outline = super::super::outline_of(&format!("{HEAD}\n{MAIN}\n")).unwrap();
    let rows = super::super::read::story_rows(&outline, "st-site", &|token| token.to_string());
    let from_rows = story_of_rows("st-site", "story/Main.xml", "", &rows);
    let read = sets[0]
        .stories
        .iter()
        .find(|story| story.reference == "st-site:story/Main")
        .unwrap();
    assert_eq!(from_rows.known, read.known, "the deleted one too");
    let shape = |story: &Story| -> Vec<(String, Vec<String>, Option<String>)> {
        story
            .activities
            .iter()
            .map(|activity| {
                (
                    activity.reference.clone(),
                    activity.actors.clone(),
                    activity.detail.clone(),
                )
            })
            .collect()
    };
    assert_eq!(from_rows.reference, read.reference);
    assert_eq!(shape(&from_rows), shape(read));
}

#[test]
fn a_story_two_activities_detail_is_the_same_story_both_times() {
    // Mid's two activities both detail Shared, whose one activity is an overlap; m2 itself is not analysed, m1 an
    // overlap. Each is Shared's state, so Mid's least is the overlap, whichever is walked first, and Top's too.
    let set = built(
        "c",
        &[
            ("Top", &[("t1aaa", Some("c:story/Mid"))]),
            (
                "Mid",
                &[("m1aaa", Some("c:story/Shared")), ("m2aaa", Some("c:story/Shared"))],
            ),
            ("Shared", &[("s1aaa", None)]),
        ],
        &["c:story/Shared#s1aaa", "c:story/Mid#m1aaa"],
    );
    let sets = [set];
    let states = States::new(&sets, None);
    assert_eq!(states.of("c:story/Mid#m2aaa"), State::Overlap);
    assert_eq!(states.of("c:story/Top#t1aaa"), State::Overlap);
    // asked again, from the kept results, and from below first
    let fresh = States::new(&sets, None);
    assert_eq!(fresh.of("c:story/Mid#m1aaa"), State::Overlap);
    assert_eq!(fresh.of("c:story/Top#t1aaa"), State::Overlap);
    assert_eq!(fresh.of("c:story/Mid#m2aaa"), State::Overlap);
}

#[test]
fn a_loop_of_detailed_stories_leaves_the_activity_that_closes_it_its_own_state() {
    // a1 → B, B's b1 → A. Walked from a1: B, then A, whose a1 closes the loop and keeps its own state (not analysed),
    // so A, B and a1 are not analysed. Walked from b1: A, then B, whose b1 closes it as an overlap, b2 is one, so
    // b1 is an overlap. A result a loop cut is kept for neither.
    let set = built(
        "c",
        &[
            ("A", &[("a1aaa", Some("c:story/B"))]),
            ("B", &[("b1aaa", Some("c:story/A")), ("b2aaa", None)]),
        ],
        &["c:story/B#b1aaa", "c:story/B#b2aaa"],
    );
    let sets = [set];
    let states = States::new(&sets, None);
    assert_eq!(states.of("c:story/A#a1aaa"), State::NotAnalysed);
    assert_eq!(states.of("c:story/B#b1aaa"), State::Overlap);
    assert_eq!(states.of("c:story/A#a1aaa"), State::NotAnalysed);
    assert!(states.memo.borrow().is_empty());
}

#[test]
fn a_state_is_named_by_its_key_or_its_words() {
    assert_eq!(State::parse("not-analysed"), Some(State::NotAnalysed));
    assert_eq!(State::parse("overlap, broken"), Some(State::OverlapBroken));
    assert_eq!(State::parse("functionally supported"), Some(State::Supported));
    assert_eq!(State::parse("nearly done"), None);
    let keys: BTreeSet<&str> = State::ALL.iter().map(|state| state.key()).collect();
    assert_eq!(keys.len(), State::ALL.len());
    let mut sorted = State::ALL;
    sorted.sort();
    assert_eq!(sorted, State::ALL);
}
