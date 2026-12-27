use super::*;
use crate::hemp::story::move_row_text;
use moqui_devkit::hemp::story::story_rows;

/// A story whose third activity has an alternate flow of two, a deleted activity, a break and a last one.
const STORY: &str = r#"<process-story title="Fulfil">
    <description>How an order goes out.</description>
    <activity id="a1" actors="Clerk"><action>takes the order</action></activity>
    <activity id="a2" actors="Clerk" removed="true"><action>prints it</action></activity>
    <activity id="a3" actors="Packer other:Shipper Clerk" detail="story/Pack">
        <condition>When all items are picked</condition>
        <action>packs the
            shipment</action>
        <link type="documents" file="docs/Packing.md"/>
    </activity>
    <alternate after="a3">
        <!-- as the carrier asks -->
        <activity id="a4" actors="Packer"><condition>If an item is damaged</condition><action>records the damage</action></activity>
        <activity id="a5" actors="Packer"><action>asks for another item of the same kind from the shelf</action></activity>
    </alternate>
    <break/>
    <activity id="a6" actors="Carrier" phase="later"><action>collects the shipment</action></activity>
</process-story>
"#;

/// A time flow of two periods with activities and an empty one.
const FLOW: &str = r#"<process-story title="Month end" kind="time-flow">
    <period name="daily">
        <activity id="b1" actors="Clerk"><action>counts the cash</action></activity>
        <activity id="b2" actors="Clerk"><action>banks it</action></activity>
        <alternate after="b2"><activity id="b3"><action>keeps it</action></activity></alternate>
    </period>
    <period name="monthly">
        <activity id="b4" actors="Accountant"><action>closes the books</action></activity>
    </period>
    <period name="yearly"/>
</process-story>
"#;

/// The live rows in order: an activity's id, with the one it is an alternate of before it (`a3>a4`), `|` for a break,
/// a period's name in brackets.
fn shown(text: &str) -> String {
    story_rows(&outline_of(text).unwrap(), "site", &str::to_string)
        .into_iter()
        .filter(|row| !row.removed)
        .map(|row| match row.kind.as_str() {
            "break" => "|".to_string(),
            "period" => format!("[{}]", row.period),
            _ if row.depth > 0 => format!("{}>{}", row.after, row.id),
            _ => row.id,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `key` put under `parent` after `previous`, as a tree posts it.
fn under(text: &str, key: &str, parent: &str, previous: &str) -> Result<String, String> {
    place_row_text(
        text,
        key,
        Place {
            parent: Some(parent),
            previous,
        },
    )
    .map_err(|err| err.to_string())
}

/// `key` put after the row `previous`, as the lanes post it.
fn after(text: &str, key: &str, previous: &str) -> Result<String, String> {
    place_row_text(text, key, Place { parent: None, previous }).map_err(|err| err.to_string())
}

/// The lines of a text, sorted: a move at one depth keeps every one.
fn lines(text: &str) -> Vec<&str> {
    let mut lines: Vec<&str> = text.lines().collect();
    lines.sort_unstable();
    lines
}

#[test]
fn a_row_goes_first_last_and_between_and_takes_its_alternate_flow_along() {
    assert_eq!(shown(STORY), "a1 a3 a3>a4 a3>a5 | a6");
    let first = under(STORY, "a3", "", "").unwrap();
    assert_eq!(shown(&first), "a3 a3>a4 a3>a5 a1 | a6");
    assert_eq!(lines(&first), lines(STORY), "nothing but the place changed");
    let last = under(STORY, "a3", "", "a6").unwrap();
    assert_eq!(shown(&last), "a1 | a6 a3 a3>a4 a3>a5");
    // back to right after the deleted one that it followed, or as the list shows it after a1
    assert_eq!(under(&last, "a3", "", "a2").unwrap(), STORY);
    assert_eq!(
        under(STORY, "a1", "", "a3").map(|text| shown(&text)).unwrap(),
        "a3 a3>a4 a3>a5 a1 | a6"
    );
    // where it is, a deleted row between not counted: nothing changes
    assert_eq!(under(STORY, "a3", "", "a1").unwrap(), STORY);
    assert_eq!(under(STORY, "a1", "", "").unwrap(), STORY);
    // a break by its number
    assert_eq!(shown(&under(STORY, "@b1", "", "a1").unwrap()), "a1 | a3 a3>a4 a3>a5 a6");
    assert!(under(STORY, "a2", "", "a6").unwrap_err().contains("restore it first"));
}

#[test]
fn a_move_leaves_every_other_break_its_key_also_with_one_in_an_alternate_flow() {
    // the break before a5 is in the flow of a3, which goes past the other one
    let story = STORY.replace(
        "        <activity id=\"a5\"",
        "        <break/>\n        <activity id=\"a5\"",
    );
    let moved = under(&story, "a3", "", "@b1").unwrap();
    assert_eq!(shown(&moved), "a1 | a3 a3>a4 | a3>a5 a6");
    // a second move made on the rows of before the first: the row before is the one that was meant
    let last = under(&moved, "a6", "", "@b1").unwrap();
    assert_eq!(shown(&last), "a1 | a6 a3 a3>a4 | a3>a5");
    let within = under(&moved, "a6", "a3", "@a3.1").unwrap();
    assert_eq!(shown(&within), "a1 | a3 a3>a4 | a3>a6 a3>a5");
}

#[test]
fn a_row_goes_into_an_alternate_flow_and_out_of_it() {
    let joined = under(STORY, "a6", "a3", "a4").unwrap();
    assert_eq!(shown(&joined), "a1 a3 a3>a4 a3>a6 a3>a5 |");
    assert_eq!(under(&joined, "a6", "", "@b1").unwrap(), STORY);
    // out, with the comment before it, and back
    let out = under(STORY, "a4", "", "a1").unwrap();
    assert_eq!(shown(&out), "a1 a4 a3 a3>a5 | a6");
    assert!(
        out.contains("\n    <!-- as the carrier asks -->\n    <activity id=\"a4\""),
        "{out}"
    );
    assert_eq!(under(&out, "a4", "a3", "").unwrap(), STORY);
    // the first under an activity makes the flow, the last out of one takes it away
    let made = under(STORY, "a6", "a1", "").unwrap();
    assert_eq!(shown(&made), "a1 a1>a6 a3 a3>a4 a3>a5 |");
    assert!(
        made.contains("<alternate after=\"a1\">\n        <activity id=\"a6\"")
            && made.contains("</activity>\n    </alternate>\n    <activity id=\"a2\""),
        "{made}"
    );
    assert_eq!(under(&made, "a6", "", "@b1").unwrap(), STORY);
    let refused = |key: &str, parent: &str| under(STORY, key, parent, "").unwrap_err();
    assert!(refused("a3", "a1").contains("has none of its own"));
    assert!(refused("a3", "a3").contains("under itself"));
    assert!(refused("a3", "a4").contains("not of another alternate flow"));
    assert!(refused("a1", "a4").contains("not of another alternate flow"));
    assert!(refused("a1", "a2").contains("restore it first"));
    assert!(refused("@b1", "a1").contains("starts with an activity"));
    assert!(refused("a1", "@b1").contains("nothing goes under a break"));
    assert!(under(STORY, "a1", "a3", "a6")
        .unwrap_err()
        .contains("not in the alternate flow"));
}

#[test]
fn an_activity_goes_from_period_to_period_and_a_period_among_the_periods() {
    assert_eq!(shown(FLOW), "[daily] b1 b2 b2>b3 [monthly] b4 [yearly]");
    let moved = under(FLOW, "b2", "@1", "b4").unwrap();
    assert_eq!(shown(&moved), "[daily] b1 [monthly] b4 b2 b2>b3 [yearly]");
    assert_eq!(under(&moved, "b2", "@0", "b1").unwrap(), FLOW);
    // the only one of its period, into an empty one, and back
    let emptied = under(FLOW, "b4", "@2", "").unwrap();
    assert!(
        emptied.contains("<period name=\"monthly\"/>")
            && emptied.contains("<period name=\"yearly\">\n        <activity"),
        "{emptied}"
    );
    assert_eq!(under(&emptied, "b4", "@1", "").unwrap(), FLOW);
    let out = under(FLOW, "b3", "@1", "").unwrap();
    assert_eq!(shown(&out), "[daily] b1 b2 [monthly] b3 b4 [yearly]");
    assert_eq!(under(&out, "b3", "b2", "").unwrap(), FLOW);
    let periods = under(FLOW, "@1", "", "").unwrap();
    assert_eq!(shown(&periods), "[monthly] b4 [daily] b1 b2 b2>b3 [yearly]");
    assert_eq!(under(&periods, "@0", "", "@1").unwrap(), FLOW);
    assert!(under(FLOW, "b1", "", "@1").unwrap_err().contains("is in a period"));
    assert!(under(FLOW, "@0", "b4", "").unwrap_err().contains("among the periods"));
    assert!(under(FLOW, "@0", "@1", "").unwrap_err().contains("among the periods"));
}

/// The rules of the module: a place given by the row before alone.
#[test]
fn below_a_row_is_worked_out_from_it() {
    let shows = |text: &str, key: &str, previous: &str| shown(&after(text, key, previous).unwrap());
    // after an activity: after its alternate flow too, and a row of that flow first in it
    assert_eq!(shows(STORY, "a6", "a3"), "a1 a3 a3>a4 a3>a5 a6 |");
    assert_eq!(shows(STORY, "a5", "a3"), "a1 a3 a3>a5 a3>a4 | a6");
    // after a row of an alternate flow: joined between two, not after the last; its own rows stay in it
    assert_eq!(shows(STORY, "a6", "a4"), "a1 a3 a3>a4 a3>a6 a3>a5 |");
    assert_eq!(shows(STORY, "a6", "a5"), "a1 a3 a3>a4 a3>a5 a6 |");
    assert_eq!(shows(STORY, "a4", "a5"), "a1 a3 a3>a5 a3>a4 | a6");
    assert_eq!(shows(STORY, "a5", "a1"), "a1 a5 a3 a3>a4 | a6");
    // the row before goes with it: it stays
    assert_eq!(after(STORY, "a3", "a4").unwrap(), STORY);
    assert_eq!(after(STORY, "a3", "a5").unwrap(), STORY);
    // a break, no row, a heading, the last row of a period
    assert_eq!(shows(STORY, "a1", "@b1"), "a3 a3>a4 a3>a5 | a1 a6");
    assert_eq!(shows(STORY, "a6", ""), "a6 a1 a3 a3>a4 a3>a5 |");
    assert_eq!(shows(FLOW, "b4", ""), "[daily] b4 b1 b2 b2>b3 [monthly] [yearly]");
    assert_eq!(shows(FLOW, "b1", "@2"), "[daily] b2 b2>b3 [monthly] b4 [yearly] b1");
    assert_eq!(shows(FLOW, "b1", "b4"), "[daily] b2 b2>b3 [monthly] b4 b1 [yearly]");
    assert_eq!(shows(FLOW, "b4", "b3"), "[daily] b1 b2 b2>b3 b4 [monthly] [yearly]");
    assert_eq!(shows(FLOW, "@0", "b4"), "[monthly] b4 [daily] b1 b2 b2>b3 [yearly]");
    // a flow of its own does not go into another's
    assert!(after(FLOW, "b2", "b4").is_ok());
    let two = under(FLOW, "b1", "b4", "").unwrap();
    assert!(after(&two, "b2", "b4").is_ok());
}

/// What a page does not show: a second alternate flow of one activity, and a deleted activity whose flow is live. A step
/// put where it is shown stays, with another actor too, and keeps to its flow when it goes above the first of it.
#[test]
fn a_row_put_where_it_is_shown_stays_whatever_is_hidden() {
    let activity = |id: &str, more: &str| {
        format!("<activity id=\"{id}\" actors=\"Clerk\"{more}><action>does</action></activity>\n")
    };
    let two = format!(
        "<process-story title=\"A\">\n    {}    <alternate after=\"a1\">\n        {}    </alternate>\n    <alternate after=\"a1\">\n        {}    </alternate>\n    {}</process-story>\n",
        activity("a1", ""), activity("b1", ""), activity("b2", ""), activity("a2", "")
    );
    assert_eq!(under(&two, "b2", "a1", "b1").unwrap(), two);
    assert_eq!(after(&two, "b2", "b1").unwrap(), two);
    let other_lane = first_actor_text(&after(&two, "b2", "b1").unwrap(), "b2", "site", "Packer").unwrap();
    assert_eq!(
        other_lane,
        two.replace("id=\"b2\" actors=\"Clerk\"", "id=\"b2\" actors=\"Packer\"")
    );
    let headless = format!(
        "<process-story title=\"A\">\n    {}    {}    <alternate after=\"a1\">\n        {}        {}    </alternate>\n    {}</process-story>\n",
        activity("a0", ""), activity("a1", " removed=\"true\""), activity("b1", ""), activity("b2", ""), activity("a2", "")
    );
    assert_eq!(after(&headless, "b1", "a0").unwrap(), headless);
    assert_eq!(under(&headless, "b1", "", "a0").unwrap(), headless);
    assert_eq!(after(&headless, "b2", "b1").unwrap(), headless);
    assert_eq!(shown(&after(&headless, "b2", "a0").unwrap()), "a0 a1>b2 a1>b1 a2");
    assert_eq!(shown(&after(&headless, "b1", "a2").unwrap()), "a0 a1>b2 a2 b1");
    assert_eq!(shown(&after(&headless, "a2", "a0").unwrap()), "a0 a2 a1>b1 a1>b2");
}

/// An alternate flow that the page does not show keeps its activity in the primary flow, and the refusal says so.
#[test]
fn a_hidden_flow_of_its_own_is_named_in_the_refusal() {
    let story = |flow: &str| {
        format!("<process-story title=\"A\">\n    <activity id=\"a1\"/>\n    <activity id=\"a2\"/>\n    <alternate after=\"a2\">{flow}</alternate>\n</process-story>\n")
    };
    let refused = |flow: &str| under(&story(flow), "a2", "a1", "").unwrap_err();
    assert!(refused("<activity id=\"b1\" removed=\"true\"/>").contains("deleted steps in an alternate flow of its own"));
    assert!(refused("<!-- none -->").contains("with no step in it"));
    assert!(refused("<activity id=\"b1\"/>").contains("has none of its own"));
}

/// The arrows and a drag by one place write the same text.
#[test]
fn an_arrow_is_a_drag_by_one_place() {
    let down = move_row_text(STORY, "a3", false).unwrap();
    assert_eq!(under(STORY, "a3", "", "@b1").unwrap(), down);
    assert_eq!(under(&down, "a3", "", "a2").unwrap(), STORY);
    assert_eq!(
        move_row_text(STORY, "a5", true).unwrap(),
        under(STORY, "a5", "a3", "").unwrap()
    );
}

#[test]
fn another_lane_changes_the_first_actor_alone() {
    let actors = |actor: &str| {
        let text = first_actor_text(STORY, "a3", "site", actor).unwrap();
        find_id(&outline_of(&text).unwrap(), "a3")
            .unwrap()
            .attr("actors")
            .map(str::to_string)
    };
    assert_eq!(actors("Carrier").as_deref(), Some("Carrier other:Shipper Clerk"));
    assert_eq!(actors("other:Shipper").as_deref(), Some("other:Shipper Clerk"));
    assert_eq!(actors("Clerk").as_deref(), Some("Clerk other:Shipper"));
    assert_eq!(first_actor_text(STORY, "a3", "site", "site:Packer").unwrap(), STORY);
    assert!(
        first_actor_text(STORY, "a3", "site", "").is_err(),
        "it has more than one"
    );
    let none = first_actor_text(STORY, "a6", "site", "").unwrap();
    assert!(none.contains("<activity id=\"a6\" phase=\"later\">"), "{none}");
    assert_eq!(
        first_actor_text(FLOW, "b3", "site", "Clerk")
            .unwrap()
            .matches("actors=")
            .count(),
        4
    );
}

#[test]
fn a_new_activity_goes_where_a_moved_one_would() {
    let fields = Fields {
        actors: Some("Clerk".into()),
        action: Some("signs".into()),
        ..Fields::default()
    };
    let order = |text: &str, previous: &str| {
        let added = add_row_text(text, "zz", previous, &fields).unwrap();
        assert_eq!(
            added
                .matches("<activity id=\"zz\" actors=\"Clerk\"><action>signs</action></activity>\n")
                .count(),
            1
        );
        let rows = story_rows(&outline_of(&added).unwrap(), "site", &|token| token.to_string());
        let at = rows.iter().position(|row| row.id == "zz").unwrap();
        let near = |at: Option<usize>| {
            at.and_then(|at| rows.get(at))
                .map(|row| row.id.clone())
                .unwrap_or_default()
        };
        format!(
            "{} zz {} {}{}",
            near(at.checked_sub(1)),
            near(Some(at + 1)),
            rows[at].after,
            rows[at].period
        )
    };
    assert_eq!(order(STORY, ""), " zz a1 ");
    assert_eq!(order(STORY, "a1"), "a1 zz a2 ");
    assert_eq!(
        order(STORY, "a3"),
        "a5 zz  ",
        "after its alternate flow, before the break"
    );
    assert_eq!(order(STORY, "a4"), "a4 zz a5 a3");
    assert_eq!(order(STORY, "a5"), "a5 zz  ", "where the primary flow goes on");
    assert_eq!(order(STORY, "a6"), "a6 zz  ");
    assert_eq!(order(FLOW, ""), " zz b1 daily");
    assert_eq!(order(FLOW, "b2"), "b3 zz  daily", "after its alternate flow");
}

/// A new activity takes no comment along that is not its own, wherever it goes.
#[test]
fn a_new_activity_leaves_the_comments_where_they_are() {
    let fields = Fields {
        action: Some("signs".into()),
        ..Fields::default()
    };
    let new = "<activity id=\"zz\"><action>signs</action></activity>\n";
    let flow = "<process-story title=\"A\" kind=\"time-flow\">\n    <period name=\"daily\">\n        <activity id=\"b1\"/> <!-- of b1 -->\n        <!-- the end -->\n    </period>\n    <period name=\"yearly\">\n        <!-- nothing is done yearly yet -->\n\n    </period>\n</process-story>\n";
    let added = |previous: &str| add_row_text(flow, "zz", previous, &fields).unwrap();
    assert_eq!(
        added("b1"),
        flow.replace("<!-- of b1 -->\n", &format!("<!-- of b1 -->\n        {new}"))
    );
    assert_eq!(
        added(""),
        flow.replace("daily\">\n", &format!("daily\">\n        {new}"))
    );
    assert_eq!(
        added("@1"),
        flow.replace("yearly\">\n", &format!("yearly\">\n        {new}"))
    );
    // no period with a row: only the one it goes in is touched
    let empty = "<process-story title=\"A\" kind=\"time-flow\">\n    <period name=\"daily\"><!-- c --></period>\n    <period name=\"yearly\"/>\n</process-story>\n";
    let last = add_row_text(empty, "zz", "@1", &fields).unwrap();
    assert!(
        last.contains("<period name=\"daily\"><!-- c --></period>")
            && last.contains(&format!("yearly\">\n        {new}")),
        "{last}"
    );
    assert_eq!(
        shown(&add_row_text(STORY, "zz", "@b1", &fields).unwrap()),
        "a1 a3 a3>a4 a3>a5 | zz a6"
    );
    assert!(add_row_text(STORY, "a1", "", &fields)
        .unwrap_err()
        .to_string()
        .contains("is taken"));
    assert!(add_row_text("<process-story title=\"A\" kind=\"time-flow\"/>", "zz", "", &fields).is_err());
}

/// The only step of an alternate flow goes to the primary flow wherever the flow is on its line, and nothing else goes.
#[test]
fn a_step_leaves_its_flow_on_any_line() {
    const A1: &str = "<activity id=\"a1\"/>";
    const A2: &str = "<activity id=\"a2\"/>";
    const FLOW: &str = "<alternate after=\"a1\"><activity id=\"b1\"/></alternate>";
    for body in [
        format!("\n    {A1} {FLOW}\n    {A2}\n"),
        format!("\n    {A1} {FLOW} {A2}\n"),
        format!("\n    {A1}{FLOW}{A2}\n"),
        format!("\n    {A1}{FLOW} {A2}\n"),
        format!("\n    {A1}\n    {FLOW} {A2}\n"),
        format!("\n    {A1}\n    {FLOW}{A2}\n"),
        format!("{A1} {FLOW} {A2}"),
        format!("{A1} {FLOW}"),
        format!(" {A1} {FLOW} "),
        format!("{A1}{FLOW}{A2}"),
        format!("\n    {A1} {FLOW} <!-- c -->\n    {A2}\n"),
        format!("\n    {A1} <!-- c --> {FLOW}\n    {A2}\n"),
    ] {
        let text = format!("<process-story title=\"A\">{body}</process-story>\n");
        let rest = if body.contains(A2) { " a2" } else { "" };
        let out = under(&text, "b1", "", "a1").unwrap_or_else(|err| panic!("{err}: {text}"));
        assert_eq!(shown(&out), format!("a1 b1{rest}"), "{text}{out}");
        assert_eq!(out.contains("<!-- c -->"), body.contains("<!-- c -->"), "{out}");
        if !rest.is_empty() {
            let out = after(&text, "b1", "a2").unwrap_or_else(|err| panic!("{err}: {text}"));
            assert_eq!(shown(&out), "a1 a2 b1", "{text}{out}");
        }
    }
}
