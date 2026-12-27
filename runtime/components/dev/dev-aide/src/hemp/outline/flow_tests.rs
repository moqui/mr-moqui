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

//! The Screen Flow Diagram (plans/archive/Dev-HEMP.md H26).

use moqui_devkit::hemp::Reference;

use super::super::summarize;
use super::super::test_support::pack;
use super::*;
use crate::hemp::links::{add_link_text, LinkTarget};
use crate::hemp::outline_of;

#[test]
fn the_screen_flow_is_mermaid_of_the_targets_with_an_outside_screen_named_with_its_component() {
    let nodes = vec![
        ("Pack".to_string(), "Pack \"open\"".to_string()),
        ("Ship".to_string(), "Ship".to_string()),
    ];
    let edge = |from: &str, element: &str, to: &str| FlowEdge {
        from: from.into(),
        element: element.into(),
        to: Reference::parse(to).unwrap(),
    };
    let edges = vec![
        edge("Pack", "Pack", "site:outline/Ship"),
        edge("Ship", "Track ${x}", "base:outline/Track"),
        edge("Ship", "", "site:outline/Gone"),
    ];
    assert_eq!(
        flow_mermaid("site", &nodes, &edges),
        "flowchart LR
    n_Pack[\"Pack #quot;open#quot;\"]
    n_Ship[\"Ship\"]
    n_Pack -->|\"Pack\"| n_Ship
    x_base_3ATrack([\"base: Track\"])
    n_Ship -->|\"Track {x}\"| x_base_3ATrack
    n_Gone[\"Gone (not there)\"]
    n_Ship --> n_Gone"
    );
    let summary = summarize(
        &outline_of(
            &add_link_text(
                &pack(),
                "site",
                Some("e2aaa"),
                "target",
                &LinkTarget::Ref("outline/Ship".into()),
            )
            .unwrap(),
        )
        .unwrap(),
        "site",
    );
    assert_eq!((summary.sections, summary.elements, summary.fields), (1, 2, 2));
    assert_eq!(summary.targets.len(), 1);
    assert_eq!(summary.targets[0].1.to_string(), "site:outline/Ship");
}

#[test]
fn two_outline_names_never_share_a_node() {
    assert_eq!(node_id("n", "Pack-List"), "n_Pack_2DList");
    assert_eq!(node_id("n", "Pack_List"), "n_Pack_5FList");
    let nodes = vec![
        ("Pack-List".to_string(), "A".to_string()),
        ("Pack_List".to_string(), "B".to_string()),
    ];
    let mermaid = flow_mermaid("site", &nodes, &[]);
    assert!(
        mermaid.contains("n_Pack_2DList[\"A\"]") && mermaid.contains("n_Pack_5FList[\"B\"]"),
        "{mermaid}"
    );
}

#[test]
fn a_board_frame_of_the_flow_links_each_node_to_its_outline() {
    let nodes = vec![("Pack".to_string(), "Pack it".to_string())];
    let edges = vec![
        FlowEdge {
            from: "Pack".into(),
            element: "Track".into(),
            to: Reference::parse("base:outline/Track").unwrap(),
        },
        FlowEdge {
            from: "Pack".into(),
            element: String::new(),
            to: Reference::parse("site:outline/Gone").unwrap(),
        },
    ];
    let (links, labels) = flow_links("site", &nodes, &edges);
    assert_eq!(
        links.into_iter().collect::<Vec<_>>(),
        vec![
            ("n_Pack".to_string(), "hemp:site:outline/Pack".to_string()),
            ("x_base_3ATrack".to_string(), "hemp:base:outline/Track".to_string()),
        ]
    );
    assert_eq!(labels["n_Pack"], "Pack it");
    assert_eq!(labels["x_base_3ATrack"], "base: Track");
}
