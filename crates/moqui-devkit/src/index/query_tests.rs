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

use super::*;
use crate::index::extract::{RefRow, ToKind};
use crate::index::Direction;

#[test]
fn a_type_filter_is_one_type_or_a_prefix() {
    assert!(type_matches("", "entity-find"));
    assert!(type_matches("hemp-", "hemp-designs"));
    assert!(type_matches("hemp-designs", "hemp-designs"));
    assert!(!type_matches("hemp-designs", "hemp-design"));
    assert!(!type_matches("hemp", "hemp-designs"), "a prefix ends in -");
    assert!(!type_matches("hemp-", "entity-find"));
    assert!(type_filter_problem("hemp-").is_none());
    assert!(type_filter_problem("hemp-%").is_some());
    assert!(type_filter_problem("entity_find").is_some());
    assert!(type_condition("").is_none());
    assert!(type_condition("hemp-").is_some());
}

#[test]
fn a_name_spells_ids_exactly() {
    assert_eq!(
        exact_ids("entity:mantle.order.OrderHeader"),
        ["entity:mantle.order.OrderHeader"]
    );
    assert_eq!(exact_ids("service:a.B.verb#Noun"), ["service:a.B.verb#Noun"]);
    assert_eq!(
        exact_ids("component://my-site/screen/MySite/Pack.xml"),
        [
            "component://my-site/screen/MySite/Pack.xml",
            "screen:component://my-site/screen/MySite/Pack.xml"
        ]
    );
    assert_eq!(
        exact_ids("my-site:story/FulfilOrder#a7k2"),
        [
            "my-site:story/FulfilOrder#a7k2",
            "activity:my-site:story/FulfilOrder#a7k2"
        ]
    );
    assert_eq!(
        exact_ids("my-site:story/FulfilOrder"),
        ["my-site:story/FulfilOrder", "story:my-site:story/FulfilOrder"]
    );
    assert_eq!(
        exact_ids("my-site:actors#Packer"),
        ["my-site:actors#Packer", "actor:my-site:actors#Packer"]
    );
    // two kinds share the analysis's item letter
    assert_eq!(
        exact_ids("my-site:analysis/FulfilOrder#n3kd")[1..],
        [
            "overlap:my-site:analysis/FulfilOrder#n3kd",
            "gap:my-site:analysis/FulfilOrder#n3kd"
        ]
    );
    assert_eq!(
        exact_ids("component://my-site/src/pack.rs"),
        [
            "component://my-site/src/pack.rs",
            "file:component://my-site/src/pack.rs"
        ]
    );
    assert!(exact_ids("  ").is_empty());
    assert_eq!(exact_ids("OrderHeader"), ["OrderHeader"]);
}

fn artifact(id: &str, kind: &str, parent: Option<&str>) -> ArtifactRow {
    let name = id.split_once(':').map_or(id, |(_, name)| name).to_string();
    ArtifactRow {
        id: id.to_string(),
        kind: kind.to_string(),
        short_name: name.rsplit(['/', '#', '.']).next().unwrap_or(&name).to_string(),
        name,
        component: "my-site".to_string(),
        path: "/c/my-site/x.xml".to_string(),
        line: 1,
        column: 1,
        summary: String::new(),
        parent: parent.map(str::to_string),
        origin: String::new(),
        marks: String::new(),
    }
}

fn reference(from: &str, ref_type: &str, to: &str) -> RefRow {
    RefRow {
        from: from.to_string(),
        to_kind: ToKind::Location,
        to_name: to.to_string(),
        to_scope: String::new(),
        ref_type: ref_type.to_string(),
        line: 2,
        column: 1,
        to_id: Some(to.to_string()),
        resolved: true,
        operation: String::new(),
        origin: String::new(),
        origin_hash: String::new(),
        pin: None,
    }
}

/// The type filter in the memory index and its reference table, and the exact lookup, which offers candidates and
/// never answers with a near match.
#[test]
fn the_memory_index_filters_by_type_and_looks_up_exactly() {
    let index = MemoryIndex {
        artifacts: vec![
            artifact("entity:a.Order", "entity", None),
            artifact("field:a.Order.statusId", "field", Some("entity:a.Order")),
            artifact("story:my-site:story/FulfilOrder", "story", None),
            artifact(
                "data-statement:my-site:data-statement/Orders#d4kq",
                "data-statement",
                None,
            ),
            artifact("service:a.Orders.place#Order", "service", None),
        ],
        refs: vec![
            (
                "/c/my-site/x.xml".to_string(),
                reference(
                    "data-statement:my-site:data-statement/Orders#d4kq",
                    "hemp-implements",
                    "field:a.Order.statusId",
                ),
            ),
            (
                "/c/my-site/x.xml".to_string(),
                reference("service:a.Orders.place#Order", "entity-find", "entity:a.Order"),
            ),
            (
                "/c/my-site/x.xml".to_string(),
                reference(
                    "service:a.Orders.place#Order",
                    "entity-update",
                    "field:a.Order.statusId",
                ),
            ),
        ],
        ..MemoryIndex::default()
    };
    let types = |entries: Vec<crate::index::RefEntry>| -> Vec<String> {
        entries.into_iter().map(|entry| entry.ref_type).collect()
    };
    assert_eq!(index.refs("entity:a.Order", Direction::In).len(), 3);
    assert_eq!(
        types(index.refs_of_type("entity:a.Order", Direction::In, "hemp-")),
        ["hemp-implements"]
    );
    assert_eq!(
        types(index.refs_filtered("entity:a.Order", Direction::In, &["service".to_string()], "entity-")),
        ["entity-find", "entity-update"]
    );
    let table = index.ref_table();
    assert_eq!(
        types(table.refs_of_type("entity:a.Order", Direction::In, "hemp-implements")),
        ["hemp-implements"]
    );
    assert!(table
        .refs_of_type("entity:a.Order", Direction::In, "hemp-designs")
        .is_empty());

    assert_eq!(
        index.exact("my-site:story/FulfilOrder").map(|found| found.id),
        Some("story:my-site:story/FulfilOrder".to_string())
    );
    assert!(index.named("FulOrd").is_some(), "named falls back to a match");
    assert!(index.exact("FulOrd").is_none());
    match index.lookup("FulOrd") {
        Lookup::Missing { candidates } => {
            assert_eq!(candidates[0].id, "story:my-site:story/FulfilOrder");
        }
        Lookup::Found { artifact } => panic!("found {}", artifact.id),
    }
    assert!(matches!(index.lookup("entity:a.Order"), Lookup::Found { .. }));
}
