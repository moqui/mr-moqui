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

/// The keys of the breaks and periods of a story, in its order.
fn by_place(node: &OutlineNode) -> Vec<String> {
    let mut found = Vec::new();
    for child in &node.children {
        if matches!(child.name.as_str(), "break" | "period") {
            found.push(format!(
                "@{}",
                child.path.iter().map(ToString::to_string).collect::<Vec<_>>().join(".")
            ));
        }
        found.extend(by_place(child));
    }
    found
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
                ("break" | "period", _) => format!(
                    "@{}",
                    child.path.iter().map(ToString::to_string).collect::<Vec<_>>().join(".")
                ),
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

/// Every place of every item of `text` that the tree (its parent said) and the lanes (the row before alone) can post,
/// there and back: the same bytes again, and on the way nothing but the place changed. Of a file with more than `most`
/// rows, that many of them spread over it, each to every place. The number of moves that changed something.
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
    let moving: Vec<_> = rows.iter().filter(|row| !row.0.starts_with('@')).collect();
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
            // a break's and a period's key is its place: the one it has now
            let now = by_place(&outline_of(&moved).unwrap());
            let now = |key: &str| {
                let nth = named.iter().position(|other| other == key);
                nth.map_or_else(|| key.to_string(), |nth| now[nth].clone())
            };
            let (parent, previous) = (now(parent), now(previous));
            let back = Place {
                parent: Some(&parent),
                previous: &previous,
            };
            let again = place_text(&moved, key, back).unwrap_or_else(|err| panic!("{name}: {key} back: {err}"));
            assert!(again == text, "{name}: {key} {place:?} and back:\n{again}");
        }
    }
    count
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
    println!("{sets} sets, {files} files, {count} moves");
    assert!(sets > 0 && count > 0);
}
