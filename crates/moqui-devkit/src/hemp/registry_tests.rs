use std::collections::BTreeSet;

use super::*;
use crate::schema;

fn digest(root: &str) -> std::sync::Arc<schema::Digest> {
    schema::digest(&moqui_core::context::framework_dir().join("xsd"), root)
        .unwrap_or_else(|| panic!("no digest for {root}"))
}

#[test]
fn the_registry_and_the_schema_agree() {
    // Every XML file kind's root is a schema root, and every item's element is declared under it.
    for file in FILES.iter().filter(|file| !file.root.is_empty()) {
        assert!(schema::ROOTS.contains(&(file.root, "mr-hemp.xsd")), "{}", file.root);
        let digest = digest(file.root);
        // a renamed or moved file leaves its alias on its root (§3.2)
        assert!(digest.elements[0].attribute("was").is_some(), "{}@was", file.root);
        if let Some(names) = file.names {
            assert!(
                digest.elements[0].attribute(names).is_some_and(|a| a.required),
                "{}@{names}",
                file.root
            );
        }
        for item in ITEMS.iter().filter(|item| item.root == file.root) {
            let element = digest
                .element(item.element)
                .unwrap_or_else(|| panic!("{} in {}", item.element, file.root));
            if item.prefix.is_some() {
                assert!(element.attribute("id").is_some_and(|a| a.required), "{}", item.kind);
            }
            assert!(
                element.attribute("removed").is_some() && element.attribute("was").is_some(),
                "{}",
                item.kind
            );
        }
    }

    // The link element's types are the registry's link types that are written as <link>.
    let link = digest("requirements");
    let types: BTreeSet<String> = link
        .element("link")
        .unwrap()
        .attribute("type")
        .unwrap()
        .values
        .iter()
        .cloned()
        .collect();
    let written: BTreeSet<String> = LINKS
        .iter()
        .filter(|link| !matches!(link.name, "actors" | "detail" | "drawn" | "tag"))
        .map(|link| link.name.to_string())
        .collect();
    assert_eq!(types, written);
}

#[test]
fn every_kind_a_link_names_is_known_and_ids_are_unique_in_a_file() {
    let kinds: BTreeSet<&str> = FILES
        .iter()
        .map(|file| file.kind)
        .chain(ITEMS.iter().map(|item| item.kind))
        .collect();
    for link in LINKS {
        assert!(
            link.ref_type.starts_with(crate::hemp::REF_TYPE_PREFIX),
            "{}",
            link.ref_type
        );
        for from in link.from {
            assert!(kinds.contains(from), "{} from {from}", link.ref_type);
        }
        if let Target::Hemp(to) = link.to {
            for to in to {
                assert!(kinds.contains(to), "{} to {to}", link.ref_type);
            }
        }
        // A type's rows share one flow, which the trace reads by type.
        assert!(
            rows_of_ref_type(link.ref_type).all(|row| row.flow == link.flow),
            "{}",
            link.ref_type
        );
        // so does whether it carries a pin, which is of what an activity says
        assert_eq!(is_pinned(link.ref_type), link.pinned, "{}", link.ref_type);
        assert!(
            !link.pinned || link.to == Target::Hemp(&["activity"]),
            "{}",
            link.ref_type
        );
    }
    for file in FILES {
        let letters: Vec<char> = ITEMS
            .iter()
            .filter(|item| item.root == file.root)
            .filter_map(|item| item.prefix)
            .collect();
        let distinct: BTreeSet<char> = letters.iter().copied().collect();
        // An overlap and a gap share their letter: they are one sequence of descriptions.
        let shared = usize::from(file.root == "analysis");
        assert_eq!(letters.len(), distinct.len() + shared, "{}", file.kind);
    }
    assert_eq!(
        link_type("implements", "process-outline").unwrap().to,
        Target::Artifact(&["service", "seca", "eeca"])
    );
    assert!(link_type("implements", "outline-element").unwrap().optional);
    assert!(link_type("implements", "activity").is_none());
    assert_eq!(flow_of("hemp-designs"), Some(Flow::Requirements));
    assert_eq!(flow_of("extend"), None);
}

#[test]
fn a_path_under_hemp_has_its_file_kind() {
    let kind = |path: &str| file_of_path(path).map(|file| file.kind);
    assert_eq!(kind("story/FulfilOrder.xml"), Some("story"));
    assert_eq!(kind("actors.xml"), Some("actors"));
    assert_eq!(kind("data-statement/Party.xml"), Some("data-concept"));
    assert_eq!(kind("board/Interview.excalidraw"), Some("board"));
    assert_eq!(kind("outline/Pack.excalidraw"), Some("board"));
    assert_eq!(kind("graphic-design/Look.xml"), Some("graphic-design"));
    assert_eq!(kind("deployment/GoLive.xml"), Some("deployment-plan"));
    assert_eq!(kind("outline/Pack.png"), None);
    assert_eq!(kind("outline/Pack/image.png"), None);
    assert_eq!(kind("supporting/PackSlip.pdf"), None);
    assert_eq!(kind("story/sub/Deep.xml"), None);
    assert_eq!(kind("story.xml"), None);
    assert_eq!(file_of_root("process-story").unwrap().place, Place::Dir("story"));
    assert_eq!(
        item_of_element("system-interface", "field").unwrap().kind,
        "interface-field"
    );
}
