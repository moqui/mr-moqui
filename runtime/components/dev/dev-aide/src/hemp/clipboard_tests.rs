use super::*;
use crate::hemp::links::rewrite_xml;
use crate::hemp::read::story_rows;

const FULFIL: &str = r#"<process-story title="Fulfil Order">
    <activity id="a2xp" actors="Customer"><action>places an order</action></activity>
    <activity id="a7k2" actors="Packer base:Shipper" detail="story/PackShipment" was="story/Old#a7k2">
        <action>packs the shipment</action>
    </activity>
    <alternate after="a7k2">
        <activity id="a8wn" actors="Packer"><action>records the damaged quantity</action></activity>
    </alternate>
    <break/>
    <activity id="a4tc" actors="Carrier"><action>collects the shipment</action></activity>
</process-story>
"#;

const RETURNS: &str = r#"<process-story title="Returns">
    <activity id="a7k2" actors="Clerk"><action>receives the return</action></activity>
</process-story>
"#;

/// An outline elsewhere that links to the activities of FULFIL.
const OUTLINE: &str = r#"<screen-outline title="Pack">
    <section id="s1aa"><element id="e3m9">
        <link type="designs" ref="site:story/Fulfil#a7k2"/>
        <link type="designs" ref="site:story/Fulfil#a2xp"/>
    </element></section>
</screen-outline>
"#;

fn rows(text: &str) -> Vec<(String, String, String)> {
    story_rows(&outline_of(text).unwrap(), "x", &|token| token.to_string())
        .into_iter()
        .filter(|row| row.kind == "activity")
        .map(|row| (row.read.id, row.read.actors, row.read.was))
        .collect()
}

fn place<'a>(component: &'a str, path: &'a str) -> Place<'a> {
    Place { component, path }
}

#[test]
fn a_paste_of_a_copy_gives_new_ids_and_no_links() {
    let outline = outline_of(FULFIL).unwrap();
    let selection = selected(&outline, &["a7k2".into(), "a2xp".into()]).unwrap();
    // in file order, the moved activity with its alternate flow
    assert_eq!(selection[0].0, vec![0]);
    assert_eq!(selection[1].1, vec![vec![2]]);
    let mut taken = ids_of(&outline_of(RETURNS).unwrap());
    let prepared = prepare(
        FULFIL,
        &selection,
        &place("site", "story/Fulfil.xml"),
        &place("site", "story/Returns.xml"),
        &mut taken,
        Mode::Copy,
    )
    .unwrap();
    assert_eq!(prepared.xml.len(), 2, "a copy takes the activities alone");
    assert!(prepared.ids.iter().all(|id| !["a2xp", "a7k2"].contains(&id.as_str())));
    assert!(prepared.ids.iter().all(|id| moqui_devkit::hemp::is_item_id(id, 'a')));
    assert!(prepared.remap.is_empty() && prepared.index_ids.is_empty());
    let joined = prepared.xml.join("\n");
    assert!(!joined.contains("detail=") && !joined.contains("was="), "{joined}");
    let pasted = insert_rows(RETURNS, "a7k2", "", &joined).unwrap();
    let ids: Vec<String> = rows(&pasted).into_iter().map(|row| row.0).collect();
    assert_eq!(ids.len(), 3);
    assert_eq!(ids[0], "a7k2");
    // the links elsewhere still name the originals
    assert_eq!(rewrite_xml(OUTLINE, "other", &prepared.remap).unwrap(), None);
}

#[test]
fn a_move_to_another_story_keeps_the_id_and_links_and_records_where_it_was() {
    let outline = outline_of(FULFIL).unwrap();
    let selection = selected(&outline, &["a7k2".into()]).unwrap();
    let mut taken = ids_of(&outline_of(RETURNS).unwrap());
    // into another component, whose story has an a7k2 already
    let prepared = prepare(
        FULFIL,
        &selection,
        &place("site", "story/Fulfil.xml"),
        &place("other", "story/Returns.xml"),
        &mut taken,
        Mode::Move,
    )
    .unwrap();
    assert_eq!(prepared.xml.len(), 2, "with its alternate flow");
    let moved = &prepared.ids[0];
    assert_ne!(moved, "a7k2", "the target had the id");
    let fragment = outline_of(&prepared.xml[0]).unwrap();
    assert_eq!(fragment.attr("id"), Some(moved.as_str()));
    // the earlier alias read in its old component, then where it was now
    assert_eq!(fragment.attr("was"), Some("site:story/Old#a7k2 site:story/Fulfil#a7k2"));
    assert_eq!(fragment.attr("detail"), Some("site:story/PackShipment"));
    assert_eq!(fragment.attr("actors"), Some("Packer base:Shipper"));
    assert!(prepared.actors.contains("Packer") && !prepared.actors.contains("Shipper"));
    // the alternate flow follows the activity's new id, and its activity moved too
    let alternate = outline_of(&prepared.xml[1]).unwrap();
    assert_eq!(alternate.attr("after"), Some(moved.as_str()));
    assert_eq!(alternate.children[0].attr("was"), Some("site:story/Fulfil#a8wn"));
    // a link to it elsewhere is rewritten; one to an activity that stayed is not
    let rewritten = rewrite_xml(OUTLINE, "other", &prepared.remap).unwrap().unwrap();
    assert!(
        rewritten.contains(&format!(r#"ref="story/Returns#{moved}""#)),
        "{rewritten}"
    );
    assert!(rewritten.contains(r#"ref="site:story/Fulfil#a2xp""#));
    assert!(
        !rewritten.contains("other:story"),
        "a link into its own component is written without it"
    );
    assert_eq!(
        prepared.index_ids,
        ["activity:site:story/Fulfil#a7k2", "activity:site:story/Fulfil#a8wn"]
    );
    // the source loses it and its alternate flow
    let source = remove_paths(FULFIL, covered(&selection, Mode::Move)).unwrap();
    let ids: Vec<String> = rows(&source).into_iter().map(|row| row.0).collect();
    assert_eq!(ids, ["a2xp", "a4tc"]);
    // a second move keeps the list
    let mut taken = HashSet::new();
    let again = prepare(
        &insert_rows(RETURNS, "", "", &prepared.xml.join("\n")).unwrap(),
        &selected(
            &outline_of(&insert_rows(RETURNS, "", "", &prepared.xml.join("\n")).unwrap()).unwrap(),
            std::slice::from_ref(moved),
        )
        .unwrap(),
        &place("other", "story/Returns.xml"),
        &place("other", "story/Third.xml"),
        &mut taken,
        Mode::Move,
    )
    .unwrap();
    assert_eq!(
        outline_of(&again.xml[0])
            .unwrap()
            .attr("was")
            .map(|was| was.split(' ').count()),
        Some(3)
    );
}

#[test]
fn a_move_within_one_story_is_a_reorder_with_nothing_recorded() {
    let outline = outline_of(FULFIL).unwrap();
    let selection = selected(&outline, &["a2xp".into()]).unwrap();
    let mut taken = ids_of(&outline);
    let here = place("site", "story/Fulfil.xml");
    let prepared = prepare(FULFIL, &selection, &here, &here, &mut taken, Mode::Move).unwrap();
    assert_eq!(prepared.ids, ["a2xp"]);
    assert!(prepared.remap.is_empty());
    let moved = move_within(FULFIL, &selection, &prepared.xml, "a4tc", "").unwrap();
    let ids: Vec<String> = rows(&moved).into_iter().map(|row| row.0).collect();
    assert_eq!(ids, ["a7k2", "a8wn", "a4tc", "a2xp"]);
    assert!(!moved.contains(MARK));
    assert!(
        move_within(FULFIL, &selection, &prepared.xml, "a2xp", "").is_err(),
        "below itself"
    );
}

#[test]
fn a_run_of_activities_splits_into_a_detailed_story() {
    let fields = Fields::default();
    let split = split_text(
        FULFIL,
        "site",
        "story/Fulfil.xml",
        "story/Packing.xml",
        &["a7k2".into(), "a4tc".into()],
        "Packing",
        &fields,
        &HashSet::new(),
    )
    .unwrap();
    // the run moved with its alternate flow and the break between, ids kept and where it was recorded
    let detailed = rows(&split.detailed);
    assert_eq!(
        detailed,
        [
            (
                "a7k2".to_string(),
                "Packer base:Shipper".to_string(),
                "story/Old#a7k2 story/Fulfil#a7k2".to_string()
            ),
            (
                "a8wn".to_string(),
                "Packer".to_string(),
                "story/Fulfil#a8wn".to_string()
            ),
            (
                "a4tc".to_string(),
                "Carrier".to_string(),
                "story/Fulfil#a4tc".to_string()
            ),
        ]
    );
    assert!(split.detailed.contains("<break/>"));
    assert_eq!(outline_of(&split.detailed).unwrap().attr("title"), Some("Packing"));
    // a high-level activity in its place, with the run's actors and the title as its action
    let source = story_rows(&outline_of(&split.source).unwrap(), "site", &|token| token.to_string());
    let ids: Vec<&str> = source.iter().map(|row| row.id.as_str()).collect();
    assert_eq!(ids, ["a2xp", split.high_level.as_str()]);
    let high = &source[1];
    assert_eq!(high.detail, "story/Packing");
    assert_eq!(high.actors, "Packer base:Shipper Carrier");
    assert_eq!(high.action, "Packing");
    assert_eq!(split.remap.pairs().len(), 3);
    let rewritten = rewrite_xml(OUTLINE, "site", &split.remap).unwrap().unwrap();
    assert!(rewritten.contains(r#"ref="story/Packing#a7k2""#));
    // not a run: an activity between them that is not selected
    assert!(split_text(
        FULFIL,
        "site",
        "story/Fulfil.xml",
        "story/P.xml",
        &["a2xp".into(), "a4tc".into()],
        "P",
        &fields,
        &HashSet::new()
    )
    .unwrap_err()
    .to_string()
    .contains("activity a7k2 is between them"));
}
