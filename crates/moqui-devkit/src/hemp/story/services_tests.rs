use super::*;

fn rows(text: &str) -> Vec<Row> {
    story_rows(&story_outline(text).unwrap(), "site", &|token| token.to_string())
}

const STORY: &str = r#"<process-story title="Sell">
    <activity id="a1" actors="Customer Clerk"><action>agree on an order</action></activity>
    <activity id="a2" actors="up:Customer"><action>pays</action></activity>
    <activity id="a3" actors="site:Customer"><action>signs</action></activity>
    <activity id="a4"><action>closes</action></activity>
    <activity id="a5" actors="Auditor" removed="true"><action>checks</action></activity>
</process-story>"#;

#[test]
fn a_story_counts_its_live_steps_its_actors_and_those_who_come_first() {
    assert_eq!(
        counts(&rows(STORY), "site"),
        Counts {
            step_count: 4,
            actor_count: 3,
            lane_count: 3
        }
    );
}

#[test]
fn two_actors_of_one_name_have_a_lane_each_told_apart_by_their_component() {
    let name_of = |token: &str| token.rsplit(':').next().unwrap_or(token).to_string();
    let found: Vec<(String, String)> = lanes(&rows(STORY), "site", &name_of)
        .into_iter()
        .map(|lane| (lane.lane_id, lane.title))
        .collect();
    let lane = |id: &str, title: &str| (id.to_string(), title.to_string());
    assert_eq!(
        found,
        [
            lane("site:Customer", "Customer (site)"),
            lane("up:Customer", "Customer (up)"),
            lane("", "")
        ]
    );
}

#[test]
fn a_file_that_is_no_story_says_why() {
    let problem = |text: &str| story_outline(text).unwrap_err();
    assert!(problem("<process-story>").starts_with("the file is not well-formed XML: "));
    assert_eq!(problem("<actors/>"), "the file is no process story");
    assert_eq!(
        problem(r#"<process-story><activity id="a1"/><period><activity id="a1"/></period></process-story>"#),
        "two activities have the id a1"
    );
}
