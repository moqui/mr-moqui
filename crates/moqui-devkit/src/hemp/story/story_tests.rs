use super::*;

const STORY: &str = r#"<process-story title="Fulfil Order">
    <description>How an order is fulfilled.</description>
    <activity id="a2xp" actors="Customer"><action>places an order</action></activity>
    <activity id="a5hd" actors="Clerk"><action>reserves inventory for the order</action></activity>
    <activity id="a7k2" actors="Packer" detail="story/PackShipment">
        <condition>When all items of the order are picked</condition>
        <action>packs the shipment</action>
    </activity>
    <alternate after="a7k2">
        <activity id="a8wn" actors="Packer"><condition>If an item is damaged</condition><action>records the damaged quantity</action></activity>
        <activity id="a8wo" actors="Clerk"><action>orders another</action></activity>
    </alternate>
    <break/>
    <activity id="a4tc" actors="Carrier" phase="later"><action>collects the shipment</action></activity>
    <activity id="a9m4" actors="Clerk" removed="true"><action>checks the address</action></activity>
</process-story>
"#;

/// The leads of `text`, as `from>to`, `from~to` into and out of an alternate flow.
fn drawn(text: &str) -> Vec<String> {
    let leads = leads(&xml_edit::outline(text).unwrap());
    leads
        .iter()
        .flat_map(|(from, to)| {
            to.iter()
                .map(move |lead| format!("{from}{}{}", if lead.alternate { "~" } else { ">" }, lead.key))
        })
        .collect()
}

#[test]
fn a_story_reads_as_rows_with_coarchys_sentence() {
    let rows = story_rows(&xml_edit::outline(STORY).unwrap(), "my-site", &|token| match token {
        "Packer" => "Warehouse Packer".to_string(),
        other => other.to_string(),
    });
    let packs = rows.iter().find(|row| row.id == "a7k2").unwrap();
    assert_eq!(
        packs.sentence,
        "*When all items of the order are picked,* **Warehouse Packer** packs the shipment."
    );
    assert_eq!(packs.detail_reference, "my-site:story/PackShipment");
    let damaged = rows.iter().find(|row| row.id == "a8wn").unwrap();
    assert_eq!((damaged.after.as_str(), damaged.depth), ("a7k2", 1));
    assert_eq!(rows.iter().find(|row| row.kind == "break").unwrap().key, "@b1");
    assert_eq!(
        sentence("", &["A".into(), "B".into(), "C".into()], "meet.").1,
        "A, B and C meet."
    );
}

#[test]
fn a_break_is_known_by_its_number_and_one_in_an_alternate_flow_by_its_number_there() {
    let keys = |text: &str| {
        let outline = xml_edit::outline(text).unwrap();
        let rows = story_rows(&outline, "my-site", &str::to_string);
        let keys: Vec<String> = rows
            .into_iter()
            .filter(|row| row.kind == "break")
            .map(|row| row.key)
            .collect();
        let found: Vec<String> = breaks(&outline).into_iter().map(|(key, _)| key).collect();
        assert_eq!(keys, found);
        keys.join(" ")
    };
    let flow = r#"<activity id="a1"/><alternate after="a1"><activity id="b1"/><break/><activity id="b2"/><break/></alternate>
        <alternate after="a1"><break/></alternate>"#;
    let story = |rows: &str| keys(&format!("<process-story>{rows}</process-story>"));
    assert_eq!(story(&format!("<break/>{flow}<break/>")), "@b1 @a1.1 @a1.2 @a1.3 @b2");
    // the activity with its flows past the second break: each has the key it had
    assert_eq!(story(&format!("<break/><break/>{flow}")), "@b1 @b2 @a1.1 @a1.2 @a1.3");
    assert_eq!(
        story(&format!(
            "<period name=\"daily\"><break/>{flow}</period><period name=\"weekly\"><break/></period>"
        )),
        "@b1 @a1.1 @a1.2 @a1.3 @b2"
    );
}

#[test]
fn a_step_leads_to_the_next_and_an_alternate_flow_goes_back_to_where_the_flow_goes_on() {
    assert_eq!(
        drawn(STORY),
        [
            "a2xp>a5hd",
            "a5hd>a7k2",
            "a7k2>a4tc",
            "a7k2~a8wn",
            "a8wn>a8wo",
            "a8wo~a4tc"
        ]
    );
}

#[test]
fn two_alternate_flows_of_a_step_are_apart_and_one_of_the_last_step_ends() {
    assert_eq!(
        drawn(
            r#"<process-story><activity id="a1"/><activity id="a2"/>
                <alternate after="a1"><activity id="b1"/></alternate>
                <alternate after="a1"><activity id="c1"/></alternate>
                <alternate after="a2"><activity id="d1"/></alternate></process-story>"#
        ),
        ["a1>a2", "a1~b1", "a1~c1", "a2~d1", "b1~a2", "c1~a2"]
    );
}

#[test]
fn an_alternate_flow_of_a_deleted_step_leaves_from_the_live_one_before_it() {
    assert_eq!(
        drawn(
            r#"<process-story><activity id="a1"/><activity id="a2" removed="true"/>
                <alternate after="a2"><activity id="b1" removed="true"/><activity id="b2"/></alternate>
                <activity id="a3"/></process-story>"#
        ),
        ["a1>a3", "a1~b2", "b2~a3"]
    );
}

#[test]
fn a_period_starts_by_the_clock_not_after_the_period_before_it() {
    assert_eq!(
        drawn(
            r#"<process-story kind="time-flow"><period name="daily"><activity id="a1"/><activity id="a2"/></period>
                <period name="weekly"><activity id="b1"/><activity id="b2"/></period></process-story>"#
        ),
        ["a1>a2", "b1>b2"]
    );
}

/// Files given as component, path and text.
struct Given(Vec<(&'static str, &'static str, &'static str)>);

impl StoryFiles for Given {
    fn components(&self) -> Vec<String> {
        let mut components: Vec<String> = self.0.iter().map(|(component, ..)| (*component).to_string()).collect();
        components.dedup();
        components
    }

    fn stories(&self, component: &str) -> Vec<String> {
        let of = self
            .0
            .iter()
            .filter(|(owner, path, _)| *owner == component && path.starts_with("story/"));
        of.map(|(_, path, _)| (*path).to_string()).collect()
    }

    fn text(&self, component: &str, path: &str) -> Option<String> {
        let mut of = self
            .0
            .iter()
            .filter(|(owner, at, _)| *owner == component && *at == path);
        of.next().map(|(.., text)| (*text).to_string())
    }
}

#[test]
fn an_actor_of_another_component_has_its_name_there_and_a_renamed_story_is_found() {
    let files = Given(vec![
        (
            "site",
            "story/Sell.xml",
            r#"<process-story title="Sell"><activity id="a1" actors="Clerk up:SalesRep"><action>sell</action></activity></process-story>"#,
        ),
        ("up", "actors.xml", r#"<actors><actor name="Sales Rep"/></actors>"#),
        ("up", "story/Pack.xml", r#"<process-story was="story/PackOld"/>"#),
    ]);
    let stories = Stories::default();
    assert_eq!(
        stories.rows(&files, "site", "story/Sell.xml")[0].text,
        "Clerk and Sales Rep sell."
    );
    assert_eq!(stories.title(&files, "up", "story/Pack.xml"), "Pack");
    let now = |written: &str| stories.present(&files, &Reference::parse(written).unwrap()).to_string();
    assert_eq!(now("up:story/PackOld"), "up:story/Pack");
    assert_eq!(now("up:story/None"), "up:story/None");
}
