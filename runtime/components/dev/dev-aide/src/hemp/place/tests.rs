use moqui_devkit::hemp::story::breaks;

use super::*;
use crate::hemp::process::{move_item_text, PROCESS};

/// Its tag is in two pieces, or the check would read it as one of this file.
const OUTLINE: &str = concat!(
    r#"<screen-outline title="Pack">
    <link type="implements" artifact="screen:component://site/screen/Pack.xml"/>
    <section id="s1" title="Head"/>
    <section id="s2" title="Shipment">
        <!-- he"#,
    r#"mp: site:requirements#r1 -->
        <element id="e1" kind="form" label="Quantities">
            <shows>what is packed,
                by item</shows>
            <link type="designs" ref="story/Fulfil#a3" pin="0123abcd"/>
            <field id="f1" label="Quantity"/>
            <field id="f2" label="Package"/>
        </element>
        <element id="e2" kind="label" label="Old" removed="true"/>
        <element id="e3" kind="button" label="Pack"/>
    </section>
</screen-outline>
"#
);

const PLAN: &str = r#"<deployment-plan title="Go live">
    <environment id="n1" title="Test"/>
    <environment id="n2" title="Production"><notes>the owner's</notes></environment>
    <migration id="m1" title="Open orders"/>
    <step id="c1" actors="Clerk"><text>stops</text></step>
    <step id="c2"><text>starts</text></step>
</deployment-plan>
"#;

/// `key` put at a place: `parent` `None` when it is not said.
fn placed(text: &str, key: &str, parent: Option<&str>, previous: &str) -> Result<String, String> {
    place_text(text, key, Place { parent, previous }).map_err(|err| err.to_string())
}

/// The ids of the items under `id` (the file for ""), in order.
fn ids(text: &str, id: &str) -> String {
    let outline = outline_of(text).unwrap();
    let node = if id.is_empty() {
        &outline
    } else {
        find_id(&outline, id).unwrap()
    };
    node.children
        .iter()
        .filter_map(|child| child.attr("id"))
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn an_outlines_items_go_among_those_of_their_kind() {
    let up = placed(OUTLINE, "s2", Some(""), "").unwrap();
    assert_eq!(ids(&up, ""), "s2 s1");
    assert!(
        up.find("<link type=\"implements\"").unwrap() < up.find("<section").unwrap(),
        "after the outline's links"
    );
    assert_eq!(placed(&up, "s2", Some(""), "s1").unwrap(), OUTLINE);
    let last = placed(OUTLINE, "e1", Some("s2"), "e3").unwrap();
    assert_eq!(ids(&last, "s2"), "e2 e3 e1");
    assert_eq!(placed(&last, "e1", Some("s2"), "").unwrap(), OUTLINE);
    // a deleted one is a row too
    let past = placed(OUTLINE, "e3", Some("s2"), "e1").unwrap();
    assert_eq!(ids(&past, "s2"), "e1 e3 e2");
    assert_eq!(placed(&past, "e3", Some("s2"), "e2").unwrap(), OUTLINE);
    // into an empty section, with its tag, links, pins and fields, and back
    let other = placed(OUTLINE, "e1", Some("s1"), "").unwrap();
    assert_eq!(
        (ids(&other, "s1"), ids(&other, "e1"), ids(&other, "s2")),
        ("e1".into(), "f1 f2".into(), "e2 e3".into())
    );
    assert_eq!(placed(&other, "e1", Some("s2"), "").unwrap(), OUTLINE);
    let field = placed(OUTLINE, "f1", Some("e3"), "").unwrap();
    assert_eq!((ids(&field, "e1"), ids(&field, "e3")), ("f2".into(), "f1".into()));
    assert_eq!(placed(&field, "f1", Some("e1"), "").unwrap(), OUTLINE);
    // by the row before alone: its own kind, or the row it goes in
    assert_eq!(ids(&placed(OUTLINE, "e3", None, "f1").unwrap(), "s2"), "e1 e3 e2");
    assert_eq!(ids(&placed(OUTLINE, "e1", None, "e3").unwrap(), "s2"), "e2 e3 e1");
    assert_eq!(ids(&placed(OUTLINE, "e3", None, "s1").unwrap(), "s1"), "e3");
    assert_eq!(ids(&placed(OUTLINE, "s1", None, "f2").unwrap(), ""), "s2 s1");
    // in a list whose headings are elements: after the one above, in its section, or first in its own
    let headed = placed(&other, "e3", Some(""), "e1").unwrap();
    assert_eq!((ids(&headed, "s1"), ids(&headed, "s2")), ("e1 e3".into(), "e2".into()));
    assert_eq!(ids(&placed(OUTLINE, "e3", None, "").unwrap(), "s2"), "e3 e1 e2");
    let refused = |key: &str, parent: Option<&str>, previous: &str| placed(OUTLINE, key, parent, previous).unwrap_err();
    assert_eq!(refused("e1", Some("e3"), ""), "an element goes in a section");
    assert_eq!(refused("e1", Some(""), "s1"), "an element goes in a section");
    assert_eq!(refused("f1", Some("s1"), ""), "a field goes in an element");
    assert!(refused("s1", Some("s2"), "").contains("only among the other sections"));
    assert!(refused("s2", None, "f1").contains("in itself"));
    assert!(refused("f1", Some("e2"), "").contains("restore it first"));
    assert!(refused("e2", Some("s1"), "").contains("restore it first"));
    assert!(refused("e1", Some("s1"), "e3").contains("e3 is not in s1"));
    assert!(refused("x9", Some("s1"), "").contains("no item x9"));
}

#[test]
fn a_flat_list_keeps_to_its_own_kind() {
    let last = placed(PLAN, "c1", Some(""), "c2").unwrap();
    assert_eq!(ids(&last, ""), "n1 n2 m1 c2 c1");
    assert_eq!(
        placed(&last, "c1", None, "").unwrap(),
        PLAN,
        "first of the steps, not of the file"
    );
    assert_eq!(ids(&placed(PLAN, "n2", Some(""), "").unwrap(), ""), "n2 n1 m1 c1 c2");
    for (key, parent, previous) in [("c1", Some(""), "m1"), ("c1", None, "n1"), ("m1", Some("n1"), "")] {
        let refused = placed(PLAN, key, parent, previous).unwrap_err();
        assert!(refused.contains("goes only among the other"), "{refused}");
    }
    let process = "<process-outline title=\"Reserve\">\n    <trigger>an order</trigger>\n    <step id=\"t1\"><text>one</text></step>\n    <step id=\"t2\"><text>two</text></step>\n</process-outline>\n";
    let moved = placed(process, "t2", Some(""), "").unwrap();
    assert_eq!(
        moved,
        move_item_text(&PROCESS, process, "t2", "up").unwrap(),
        "as the arrow"
    );
    assert_eq!(moved, move_item_text(&PROCESS, process, "t1", "down").unwrap());
    assert!(placed("<actors><actor id=\"x\" name=\"X\"/></actors>", "x", None, "")
        .unwrap_err()
        .contains("no order of their own"));
}

/// The breaks, periods and supporting documents of a story by what stays when they move: a name (`n` or `name`, of a
/// made file and of a period), else their number; each with its key, which is its place or its number.
fn by_place(outline: &OutlineNode) -> Vec<(String, String)> {
    fn collect(outline: &OutlineNode, node: &OutlineNode, found: &mut Vec<(String, String)>) {
        for child in &node.children {
            if matches!(child.name.as_str(), "break" | "period" | "supporting") {
                let name = child
                    .attr("n")
                    .or_else(|| child.attr("name"))
                    .or_else(|| child.attr("file"));
                let name = name.map_or_else(|| found.len().to_string(), str::to_string);
                found.push((name, key_of(outline, child)));
            }
            collect(outline, child, found);
        }
    }
    let mut found = Vec::new();
    collect(outline, outline, &mut found);
    found
}

/// The key of a row that has no id.
fn key_of(outline: &OutlineNode, node: &OutlineNode) -> String {
    if let Some(at) = breaks(outline).iter().position(|other| other.path == node.path) {
        return format!("@b{}", at + 1);
    }
    let path: Vec<String> = node.path.iter().map(ToString::to_string).collect();
    format!("@{}", path.join("."))
}

/// `key` of a row in the text `was` as it is in the text `now`.
fn key_now(was: &[(String, String)], now: &[(String, String)], key: &str) -> String {
    let name = was.iter().find(|(_, other)| other == key).map(|(name, _)| name);
    let found = name.and_then(|name| now.iter().find(|(other, _)| other == name));
    found.map_or_else(|| key.to_string(), |(_, key)| key.clone())
}

/// The rows of a file that a tree view shows, in order: each its key, the key of the row it is under and that of the
/// row before it there (of its own kind, but in a story, whose rows are one list).
fn rows_of(outline: &OutlineNode) -> Vec<(String, String, String)> {
    let story = outline.name == "process-story";
    let mut rows = Vec::new();
    let mut stack = vec![(outline, String::new())];
    while let Some((node, parent)) = stack.pop() {
        let mut previous: std::collections::HashMap<&str, String> = std::collections::HashMap::new();
        for child in &node.children {
            let key = match (child.name.as_str(), child.attr("id")) {
                ("break" | "period" | "supporting", _) => key_of(outline, child),
                ("alternate", _) => {
                    stack.push((child, child.attr("after").unwrap_or_default().to_string()));
                    continue;
                }
                (_, Some(id)) => id.to_string(),
                _ => continue,
            };
            let list = if story { "" } else { child.name.as_str() };
            let before = previous.insert(list, key.clone()).unwrap_or_default();
            rows.push((key.clone(), parent.clone(), before));
            stack.push((child, key));
        }
    }
    rows
}

/// A comment of a made file that is no item's.
const ALONE: &str = "<!-- stands alone -->";

/// The lines of a text, sorted.
fn lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.split('\n').collect();
    lines.sort_unstable();
    lines
}

/// Every place of every item of `text` that the tree (its parent said) and the lanes (the row before alone) can post,
/// there and back: the same bytes again, and on the way nothing but the place changed. Of a file with more than `most`
/// rows, that many of them spread over it, each to every place; those without an id move in a made file alone, whose rows
/// have names. The number of moves that changed something.
fn there_and_back(name: &str, text: &str, most: usize) -> usize {
    let outline = outline_of(text).unwrap();
    let story = outline.name == "process-story";
    let rows = rows_of(&outline);
    let words = |text: &str| {
        // an element that a move empties is written as one: its end is no word
        let mut words: Vec<String> = text
            .split_whitespace()
            .map(|word| word.trim_end_matches('>').trim_end_matches('/').to_string())
            .filter(|word| !word.is_empty() && !word.starts_with("</"))
            .collect();
        words.sort_unstable();
        words
    };
    let sorted = words(text);
    let named = by_place(&outline);
    let mut places = vec![(None, String::new()), (Some(String::new()), String::new())];
    for (key, parent, _) in &rows {
        places.push((None, key.clone()));
        places.push((Some(parent.clone()), key.clone()));
        places.push((Some(key.clone()), String::new()));
    }
    let mut count = 0;
    let named_rows = outline.attr("title") == Some("Made");
    let moving: Vec<_> = rows
        .iter()
        .filter(|row| named_rows || !row.0.starts_with('@'))
        .collect();
    for (key, parent, previous) in moving.iter().step_by(moving.len().div_ceil(most).max(1)) {
        for (to, before) in &places {
            let place = Place {
                parent: to.as_deref(),
                previous: before,
            };
            let Ok(moved) = place_text(text, key, place) else {
                continue;
            };
            if moved == text {
                continue;
            }
            count += 1;
            if !story {
                assert_eq!(words(&moved), sorted, "{name}: {key} {place:?}");
            }
            let now = by_place(&outline_of(&moved).unwrap());
            let [key, parent, previous] = [key, parent, previous].map(|key| key_now(&named, &now, key));
            let back = Place {
                parent: Some(&parent),
                previous: &previous,
            };
            let again = place_text(&moved, &key, back).unwrap_or_else(|err| panic!("{name}: {key} back: {err}"));
            // a comment that stands alone between two items may be on the item's other side: every line is there still
            let same = if text.contains(ALONE) {
                lines(&again) == lines(text) && rows_of(&outline_of(&again).unwrap()) == rows
            } else {
                again == text
            };
            assert!(same, "{name}: {key} {place:?} and back:\n{again}");
        }
    }
    count
}

/// The rows of a story as its pages show them, each by its name with the one it is under and its actors.
fn pages_rows(text: &str) -> Vec<String> {
    let outline = outline_of(text).unwrap();
    let names = by_place(&outline);
    let name = |key: &str| {
        let found = names.iter().find(|(_, other)| other == key);
        found.map_or_else(|| key.to_string(), |(name, _)| name.clone())
    };
    story::shown_rows(&outline)
        .iter()
        .map(|row| format!("{} in {} of {}", name(&row.key), name(&row.parent), row.after))
        .collect()
}

/// The rows of a story that its pages let move, each with the row it is under and the one before it there, and the row
/// before it in the list.
fn moving_rows(outline: &OutlineNode) -> Vec<[String; 4]> {
    let rows = story::shown_rows(outline);
    let supporting = |key: &str| {
        let mut children = outline.children.iter();
        children.any(|node| node.name == "supporting" && key_of(outline, node) == key)
    };
    let key = |row: Option<&story::Shown>| row.map_or_else(String::new, |row| row.key.clone());
    (0..rows.len())
        .filter(|at| !supporting(&rows[*at].key))
        .map(|at| {
            let sibling = rows[..at].iter().rev().find(|row| row.parent == rows[at].parent);
            [
                rows[at].key.clone(),
                rows[at].parent.clone(),
                key(sibling),
                key(rows[..at].last()),
            ]
        })
        .collect()
}

/// A row put where its page shows it is left there, by the tree and by the lanes.
fn stays_where_it_is_shown(name: &str, text: &str) {
    for [key, parent, sibling, before] in moving_rows(&outline_of(text).unwrap()) {
        for (parent, previous) in [(None, &before), (Some(parent.as_str()), &sibling)] {
            let stays = place_text(text, &key, Place { parent, previous });
            assert!(
                stays.is_ok_and(|stays| stays == text),
                "{name}: {key} where it is, {parent:?} {previous}"
            );
        }
    }
}

/// Every place of every row of the story `text` that its pages can post, by the rows that they show, there and back: the
/// pages show what they did. The number of moves.
fn as_the_pages_post(name: &str, text: &str) -> usize {
    stays_where_it_is_shown(name, text);
    let outline = outline_of(text).unwrap();
    let named = by_place(&outline);
    let shown = pages_rows(text);
    let mut count = 0;
    let rows = story::shown_rows(&outline);
    let mut places = vec![(None, ""), (Some(""), "")];
    for row in &rows {
        places.push((None, row.key.as_str()));
        places.push((Some(row.parent.as_str()), row.key.as_str()));
        places.push((Some(row.key.as_str()), ""));
    }
    for [key, under, after, _] in moving_rows(&outline) {
        for (parent, previous) in &places {
            let place = Place {
                parent: *parent,
                previous,
            };
            let Ok(moved) = place_text(text, &key, place) else {
                continue;
            };
            if moved == text {
                continue;
            }
            count += 1;
            let now = by_place(&outline_of(&moved).unwrap());
            let [key, under, after] = [&key, &under, &after].map(|key| key_now(&named, &now, key));
            let back = Place {
                parent: Some(&under),
                previous: &after,
            };
            let again = place_text(&moved, &key, back)
                .unwrap_or_else(|err| panic!("{name}: {key} {place:?} back: {err}\n{moved}"));
            assert_eq!(
                pages_rows(&again),
                shown,
                "{name}: {key} {place:?} and back:\n{moved}\n{again}"
            );
        }
    }
    count
}

/// A story with what no shipped one has: alternate flows of one and of more steps, one written on one line as Dev AIDE
/// writes a new one, a deleted step in one and at the top, comments that lead, follow and stand alone, a CDATA section, a
/// line indented less than its element, a break in a flow and a supporting document.
const MADE: &str = r#"<process-story title="Made">
    <description>What moves.</description>
    <!-- the start -->

    <!-- the first step -->
    <activity id="a1" actors="Clerk"><action>takes the order</action></activity> <!-- by phone too -->
    <alternate after="a1"><activity id="b1"><action>asks again</action></activity></alternate>
    <activity id="a2" actors="Clerk" removed="true"><action>prints it</action></activity>
    <break n="one"/>

    <!-- stands alone -->

    <activity id="a3" actors="Packer Clerk">
        <condition>When all is <![CDATA[
  <picked>]]></condition>
        <action>packs
  it</action>
    </activity>
    <alternate after="a3">
        <!-- as the carrier asks -->
        <activity id="b2"><action>records the damage</action></activity>
        <activity id="b3" removed="true"><action>waits</action></activity>
        <break n="two"/>
        <activity id="b4"><action>asks for another</action></activity> <!-- of the kind -->
    </alternate>
    <supporting file="supporting/Slip.pdf"/>
    <activity id="a4"><action>calls</action></activity>
    <!-- the end -->
</process-story>
"#;

/// A time flow with a comment alone in a period, a period with nothing in it and one with a flow that ends in another.
const MADE_FLOW: &str = r#"<process-story title="Made" kind="time-flow">
    <period name="daily">
        <activity id="b1"><action>counts</action></activity>
        <alternate after="b1"><activity id="b2"><action>counts again</action></activity></alternate>
        <break n="one"/>
        <activity id="b3"><action>banks</action></activity>
    </period>
    <period name="monthly">
        <!-- nothing is done monthly yet -->

    </period>
    <!-- about the year -->
    <period name="yearly"/>
</process-story>
"#;

/// An outline with a comment alone in a section, one that leads an element and one that follows it.
const MADE_OUTLINE: &str = r#"<screen-outline title="Made">
    <section id="s1" title="Head">
        <!-- nothing here yet -->
    </section>
    <section id="s2" title="Body">
        <!-- of the form -->
        <element id="e1" kind="form">
            <!-- of the field -->
            <field id="f1"/>
        </element> <!-- wide -->

        <!-- stands alone -->

        <element id="e2" kind="label" removed="true"/>
        <element id="e3" kind="button">
            <shows><![CDATA[
<Pack>]]></shows>
        </element>
    </section>
</screen-outline>
"#;

/// Two alternate flows of one activity, one of them apart from it, a flow whose activity is deleted, flows that show
/// nothing, and rows that share a line: what a person or an agent can write. The pages show such a file as they did after a
/// move and back; its bytes may differ.
const MADE_ODD: &[&str] = &[
    r#"<process-story title="Made">
    <activity id="a1"><action>one</action></activity>
    <alternate after="a1">
        <activity id="b1"><action>x</action></activity>
    </alternate>
    <alternate after="a1">
        <activity id="b2"><action>y</action></activity>
    </alternate>
    <activity id="a2"><action>two</action></activity>
    <alternate after="a2">
        <activity id="b3" removed="true"><action>z</action></activity>
    </alternate>
    <activity id="a3"><action>three</action></activity>
    <alternate after="a3"><!-- none yet --></alternate>
</process-story>
"#,
    r#"<process-story title="Made"><activity id="a1"><action>one</action></activity><!-- c1 --> <alternate after="a1"><activity id="b1"><action>x</action></activity></alternate> <activity id="a2"><action>two</action></activity>
    <activity id="a3"><action>three</action></activity>
    <alternate after="a3"><activity id="b3"><action>z</action></activity></alternate> <activity id="a4"><action>four</action></activity></process-story>"#,
    r#"<process-story title="Made" kind="time-flow"><period name="daily"><!-- c --></period>
    <period name="weekly"><activity id="a1"><action>one</action></activity></period> <period name="yearly"></period>
</process-story>
"#,
];

/// A flow whose activity is deleted, second in the story and first in it.
const MADE_HEADLESS: &[&str] = &[
    r#"<process-story title="Made">
    <activity id="a0"><action>zero</action></activity>
    <activity id="a1" removed="true"><action>one</action></activity>
    <alternate after="a1">
        <activity id="b1"><action>x</action></activity>
        <activity id="b2"><action>y</action></activity>
    </alternate>
    <activity id="a2"><action>two</action></activity>
</process-story>
"#,
    r#"<process-story title="Made">
    <activity id="a1" removed="true"><action>one</action></activity>
    <alternate after="a1">
        <activity id="b1"><action>x</action></activity>
        <activity id="b2"><action>y</action></activity>
    </alternate>
    <activity id="a2"><action>two</action></activity>
</process-story>
"#,
];

/// The made files, each with both line ends: the number of moves.
fn made_there_and_back() -> usize {
    let crlf = |text: &str| text.replace('\n', "\r\n");
    let mut count = 0;
    for (name, text) in [("made", MADE), ("made flow", MADE_FLOW), ("made outline", MADE_OUTLINE)] {
        for text in [text.to_string(), crlf(text)] {
            if name != "made outline" {
                count += as_the_pages_post(name, &text);
            }
            // without what a page does not show between two items, the bytes are the same again
            let nl = if text.contains('\r') { "\r\n" } else { "\n" };
            let indent = if name == "made outline" { "        " } else { "    " };
            let alone = format!("{nl}{indent}{ALONE}{nl}{nl}");
            let shown = text.replace(" removed=\"true\"", "");
            count += there_and_back(name, &shown, 99) + there_and_back(name, &shown.replace(&alone, ""), 99);
        }
    }
    for text in MADE_ODD {
        count += as_the_pages_post("odd", text) + as_the_pages_post("odd", &crlf(text));
    }
    // nothing goes into the flow of a deleted activity, so no row comes back into one
    for text in MADE_HEADLESS {
        stays_where_it_is_shown("headless", text);
    }
    count
}

#[test]
fn made_files_there_and_back() {
    let count = made_there_and_back();
    assert!(count > 1000, "{count}");
}

/// Every HEMP file under `dir` whose list has an order, each with its text.
fn ordered_files(dir: &std::path::Path) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for kind in [
        "story",
        "outline",
        "process",
        "interface",
        "scenario",
        "graphic-design",
        "deployment",
    ] {
        let Ok(entries) = std::fs::read_dir(dir.join(kind)) else {
            continue;
        };
        for path in entries.flatten().map(|entry| entry.path()) {
            if path.extension().is_some_and(|extension| extension == "xml") {
                let text = std::fs::read_to_string(&path).unwrap();
                found.push((path.display().to_string(), text));
            }
        }
    }
    found.sort();
    found
}

/// The example component's files, as people write them.
#[test]
fn every_move_there_and_back_gives_the_same_bytes() {
    let example = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../example/hemp");
    let mut count = there_and_back("outline", OUTLINE, 99) + there_and_back("plan", PLAN, 99);
    for (name, text) in ordered_files(&example) {
        count += there_and_back(&name, &text, 3);
    }
    assert!(count > 200, "{count}");
}

/// Every file of every component's set here, as it is on disk; nothing is written.
#[test]
#[ignore = "reads every HEMP set of the installation, minutes in a debug build"]
fn every_set_there_and_back() {
    let components = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut sets = 0;
    let (mut files, mut count) = (0, 0);
    for group in std::fs::read_dir(components).unwrap().flatten() {
        let Ok(entries) = std::fs::read_dir(group.path()) else {
            continue;
        };
        for set in entries
            .flatten()
            .map(|entry| entry.path().join("hemp"))
            .filter(|set| set.is_dir())
        {
            sets += 1;
            for (name, text) in ordered_files(&set) {
                files += 1;
                count += there_and_back(&name, &text, 8);
            }
        }
    }
    println!(
        "{sets} sets, {files} files, {count} moves; made files, {} moves",
        made_there_and_back()
    );
    assert!(sets > 0 && count > 0);
}
