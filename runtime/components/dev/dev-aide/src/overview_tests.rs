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

//! The Overview's counts on fixture sets: a site whose summary story reaches an upstream component
//! (`testdata/overview/`), the example component's set as the book's appendix has it, and a component with no `hemp/`.

use std::collections::BTreeSet;
use std::path::PathBuf;

use super::*;

/// The index of a test: the ids it has, and the component's built artifacts (none: not built yet).
struct FakeJoins {
    ids: Option<BTreeSet<String>>,
    built: Option<Built>,
}

impl Joins for FakeJoins {
    fn existing(&self, ids: &BTreeSet<String>) -> Option<BTreeSet<String>> {
        self.ids.as_ref().map(|have| ids.intersection(have).cloned().collect())
    }

    fn built(&self, _component: &str) -> Option<Built> {
        self.built
    }
}

fn fixture(component: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("src/testdata/overview")
        .join(component)
}

fn card<'a>(overview: &'a Overview, name: &str) -> &'a Card {
    overview
        .cards
        .iter()
        .find(|card| card.name == name)
        .unwrap_or_else(|| panic!("no card {name}"))
}

#[test]
fn what_is_in_a_deleted_item_is_not_there() {
    let outline = r#"<screen-outline title="Pack">
        <section id="s1aaa"><element id="e1aaa" label="Kept"/><element id="e2aaa" removed="true"/></section>
        <section id="s2aaa" removed="true"><element id="e3aaa" label="In a deleted section"/></section>
    </screen-outline>"#;
    let root = MNode::parse_text("Pack.xml", outline).unwrap();
    let found: Vec<Option<String>> = items(&root, "element")
        .iter()
        .map(|node| node.attribute("id"))
        .collect();
    assert_eq!(found, [Some("e1aaa".to_string())]);
}

fn site_overview(joins: &FakeJoins) -> Overview {
    let load = |component: &str| match component {
        "upstream-co" => Some(read_set(component, &fixture(component))),
        _ => None,
    };
    count(
        read_set("my-site", &fixture("my-site")),
        true,
        &["my-site".to_string()],
        &[],
        &load,
        joins,
    )
}

fn indexed() -> FakeJoins {
    FakeJoins {
        ids: Some(
            [
                "screen:component://my-site/screen/MySite/Order.xml",
                "script:component://my-site/test/Order.spec.js",
                "service:my.site.OrderServices.import#Orders",
            ]
            .into_iter()
            .map(str::to_string)
            .collect(),
        ),
        built: Some(Built {
            entities: 3,
            services: 7,
            data_files: 2,
            specs: 4,
        }),
    }
}

#[test]
fn the_site_counts_follow_its_detail_links_into_upstream_components() {
    let overview = site_overview(&indexed());
    assert_eq!(overview.reached, ["my-site", "upstream-co"]);
    assert_eq!(overview.not_loaded, ["ghost"]);
    // the summary's four and Ship's one (its tombstone left out), and the three of the upstream story it reaches; the
    // upstream story it does not reach (Other) is not counted, and the loop back to the summary stops the walk
    assert_eq!(overview.stories, 3);
    assert_eq!(overview.activities, 8);
    assert_eq!(overview.upstream_activities, 3);
    let stories = card(&overview, "Process Story");
    assert_eq!(stories.count, Some(8));
    assert_eq!(stories.count_text, "3 stories, 8 activities, 3 upstream");
    assert_eq!(
        stories.split,
        vec![
            Part {
                component: "my-site".into(),
                count: 5,
                upstream: false
            },
            Part {
                component: "upstream-co".into(),
                count: 3,
                upstream: true
            },
        ]
    );
    assert_eq!(stories.split_text, "my-site 5, upstream-co 3");
    // Packer is not the site's actor, Weigher no one's
    assert_eq!(stories.coverage, Some(2));
    assert_eq!(stories.coverage_text, "2 activities without an actor definition");
    // the site's two actors, and the upstream actor a reached activity names (not Picker)
    assert_eq!(card(&overview, "Actor Definition").count_text, "3 actors, 1 upstream");
    // a nested objective counts, and so does the upstream activity it serves
    let case = card(&overview, "Business Case");
    assert_eq!(
        (case.count, case.coverage, case.coverage_of),
        (Some(2), Some(2), Some(8))
    );
    assert_eq!(
        card(&overview, "Requirement Statement").coverage_text,
        "1 idea not yet incorporated"
    );
    // the upstream statement of a reached activity counts; the one of the story not reached does not
    let statements = card(&overview, "Data Statement");
    assert_eq!(statements.count, Some(1));
    assert_eq!(statements.split_text, "upstream-co 1");
    // every card names its upstream part, not only the stories'
    assert_eq!(statements.count_text, "1 statement, 1 upstream");
    // the Order outline was made from what its activity said before; the Track outline's link has no pin
    let outlines = card(&overview, "Screen Outline");
    assert_eq!(
        (outlines.changed, outlines.changed_text.as_str()),
        (1, "1 link changed since")
    );
    assert_eq!(stories.changed_text, "1 activity changed since");
    assert_eq!((statements.changed, statements.changed_text.as_str()), (0, ""));
    assert_eq!(overview.changed_text, "2 links changed since");
    assert!(overview.site && overview.has_hemp && !overview.start_story && overview.indexed);
}

#[test]
fn a_component_with_no_analysis_has_every_activity_a_gap() {
    let overview = site_overview(&indexed());
    // the site has no analysis: its five activities are gaps; the upstream one analyses two of its three, the second
    // by a partial overlap and a gap, which counts as the partial overlap
    let gaps = card(&overview, "Gap Description");
    assert_eq!(gaps.count, Some(5));
    assert_eq!(gaps.count_text, "5 activities");
    let overlaps = card(&overview, "Overlap Description");
    assert_eq!(overlaps.count_text, "2 activities (1 partial), 2 upstream");
    assert_eq!(overlaps.coverage_text, "1 activity not analysed");
    // the gap activities are the gaps and the partial overlap; the two outlines design two of them
    let outlines = card(&overview, "Screen Outline");
    assert_eq!(
        (outlines.count, outlines.coverage, outlines.coverage_of),
        (Some(2), Some(2), Some(6))
    );
    // the derived states of the story rows (§3.6): the two outlined gaps designed (a prototype and a screen that is
    // gone build neither), the high-level activities the least of their detailed stories': the one into a component
    // not loaded is unknown, and so are the upstream partial overlap, whose detail loops back to the summary, and the
    // summary's activity that details its story; then the upstream overlap and the one not analysed
    assert_eq!(overview.states_text, "3 unknown, 1 not analysed, 3 designed, 1 overlap");
    assert_eq!(overview.states.iter().map(|state| state.count).sum::<usize>(), 8);
    assert_eq!(overview.states[0].state, "unknown");
}

#[test]
fn the_joins_to_what_is_built_count_only_what_the_index_has() {
    let overview = site_overview(&indexed());
    // Order's prototype is indexed and it has an image; Track has only a sketch, and its screen is gone
    let wireframes = card(&overview, "Functional Wireframe");
    assert_eq!(wireframes.count_text, "1 prototype or image");
    assert_eq!(wireframes.coverage_text, "1 outline with only a layout sketch");
    assert_eq!(card(&overview, "Screen").count_text, "0 of 2 outlines finished");
    assert_eq!(
        card(&overview, "Screen Flow Diagram").count_text,
        "derived: 1 transition"
    );
    let mapping = card(&overview, "Data Mapping");
    assert_eq!((mapping.count, mapping.coverage), (Some(1), Some(1)));
    assert_eq!(card(&overview, "Data Model").count_text, "3 entities and extensions");
    assert_eq!(card(&overview, "Service & API").count, Some(7));
    assert_eq!(card(&overview, "Initial Data").count_text, "2 data files");
    let specs = card(&overview, "Low Level (Task) Test Scenario");
    // the regression specs, with no coverage line: a scenario's spec is in the acceptance suite
    // (plans/archive/Dev-HEMP.md 6)
    assert_eq!((specs.count, specs.coverage), (Some(4), None));
    assert_eq!(specs.coverage_text, "");
    assert_eq!(
        card(&overview, "High Level Test Scenario").coverage_text,
        "1 of 3 stories with one"
    );
    // the outline the design is for is one of the two; the page of the story and of the outline is one, and the page
    // that is not there is none
    let design = card(&overview, "Graphic Design");
    assert_eq!(design.count_text, "1 design, 1 style rule");
    assert_eq!(design.coverage_text, "1 of 2 outlines with one");
    let pages = card(&overview, "End User Documentation");
    assert_eq!(pages.count_text, "1 page linked");
    assert_eq!(pages.coverage_text, "1 of 3 stories and 1 of 2 outlines with a page");
    let plan = card(&overview, "Deployment and Migration Plan");
    assert_eq!(plan.count_text, "1 plan, 2 steps");
    assert_eq!(plan.coverage_text, "1 of 2 migration items with a service or data file");
    assert_eq!(plan.changed_text, "1 link changed since");

    // before the index is built a link is counted as written, and the index's own counts wait for it
    let waiting = site_overview(&FakeJoins { ids: None, built: None });
    assert!(!waiting.indexed);
    assert_eq!(card(&waiting, "Screen").count, Some(1));
    assert_eq!(card(&waiting, "Data Model").count, None);
    assert_eq!(
        card(&waiting, "Data Model").count_text,
        "counted once the index is built"
    );
}

#[test]
fn the_example_set_is_counted_as_its_own_component() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../example");
    let load = |_: &str| -> Option<HempSet> { panic!("a component that is not a site follows no detail link") };
    let overview = count(read_set("example", &dir), false, &[], &[], &load, &indexed());
    assert_eq!(overview.reached, ["example"]);
    assert_eq!(card(&overview, "Process Story").count_text, "2 stories, 11 activities");
    assert!(card(&overview, "Process Story").split.is_empty());
    assert_eq!(card(&overview, "Process Story").coverage, Some(0));
    assert_eq!(card(&overview, "Actor Definition").count, Some(2));
    assert_eq!(card(&overview, "Experience Story").count, Some(1));
    // no analysis: all eleven are gaps, none is left not analysed
    assert_eq!(card(&overview, "Gap Description").count, Some(11));
    assert_eq!(card(&overview, "Gap Description").coverage, Some(0));
    let outlines = card(&overview, "Screen Outline");
    assert_eq!(
        (outlines.count, outlines.coverage, outlines.coverage_of),
        (Some(1), Some(5), Some(11))
    );
    // the wireframe image beside the outline
    assert_eq!(card(&overview, "Functional Wireframe").count, Some(1));
    assert_eq!(card(&overview, "Data Statement").count, Some(23));
    let mapping = card(&overview, "Data Mapping");
    assert_eq!((mapping.count, mapping.coverage), (Some(16), Some(4)));
}

#[test]
fn a_component_with_no_hemp_set_counts_zeros_and_offers_the_first_story() {
    let load = |_: &str| -> Option<HempSet> { None };
    let overview = count(
        read_set("bare", &fixture("bare")),
        true,
        &["bare".to_string()],
        &[],
        &load,
        &indexed(),
    );
    assert!(!overview.has_hemp);
    assert!(overview.start_story);
    assert_eq!(card(&overview, "Process Story").count_text, "0 stories, 0 activities");
    assert_eq!(
        card(&overview, "Business Case").coverage_text,
        "0 of 0 activities linked to an objective"
    );
    // the index's counts are the component's own still
    assert_eq!(card(&overview, "Service & API").count, Some(7));
}

/// The instance's own work: the site components first, then the components of a root developed here (an app built in
/// place), each once; another root's components are upstream.
#[test]
fn the_own_components_are_the_sites_and_the_developed_roots() {
    use crate::roots::{Root, RootComponent, RootKind};
    let root = |id: &str, developed: bool, components: &[&str]| Root {
        id: id.into(),
        label: id.into(),
        path: PathBuf::from(format!("/r/{id}")),
        kind: RootKind::Git,
        components: components
            .iter()
            .map(|name| RootComponent {
                name: (*name).to_string(),
                path: format!("runtime/components/addon/{name}"),
                site: false,
            })
            .collect(),
        upstream: !developed,
        read_only: false,
        developed,
        developed_set: developed,
        publish_branch: None,
        publish_branch_required: false,
        hosted: None,
        worktree_of: None,
        conversation_id: None,
        worktree_user_id: None,
        discovered: false,
        instructions_trusted: None,
        hosted_branch: None,
    };
    let roots = [
        root("mr-moqui", false, &["framework", "tools"]),
        root("mr-marble", true, &["mr-marble", "my-site"]),
        root("mr-mantle", false, &["mr-mantle"]),
    ];
    let own = own_components(&["my-site".to_string()], &roots);
    assert_eq!(own, ["my-site", "mr-marble"]);
    assert_eq!(own_components(&[], &roots[..1]), Vec::<String>::new());
}
