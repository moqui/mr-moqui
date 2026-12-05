use super::*;

#[test]
fn a_reference_parses_and_prints_in_its_one_form() {
    let item = Reference::parse("my-site:story/FulfilOrder#a7k2").unwrap();
    assert_eq!(item.component.as_deref(), Some("my-site"));
    assert_eq!(
        (item.path.as_str(), item.id.as_deref()),
        ("story/FulfilOrder", Some("a7k2"))
    );
    assert_eq!((item.dir(), item.name()), (Some("story"), "FulfilOrder"));
    assert_eq!(item.to_string(), "my-site:story/FulfilOrder#a7k2");
    assert_eq!(
        item.index_id("activity", "other"),
        "activity:my-site:story/FulfilOrder#a7k2"
    );
    assert_eq!(item.file().to_string(), "my-site:story/FulfilOrder");

    // Inside a hemp file the component may be left out; it is filled in from the file's own.
    let local = Reference::parse("story/FulfilOrder#a7k2").unwrap();
    assert_eq!(local.component, None);
    assert_eq!(local.qualified("my-site"), item);
    assert_eq!(
        local.index_id("activity", "my-site"),
        "activity:my-site:story/FulfilOrder#a7k2"
    );

    let single = Reference::parse("my-site:actors#Packer").unwrap();
    assert_eq!(
        (single.dir(), single.name(), single.id.as_deref()),
        (None, "actors", Some("Packer"))
    );

    for bad in [
        "",
        ":story/X",
        "my-site:",
        "story//X",
        "story/../X",
        "story/X#",
        "a/b:story/X",
        "story/X#a#b",
    ] {
        assert_eq!(Reference::parse(bad), None, "{bad}");
    }
}

#[test]
fn ids_actors_and_tags() {
    assert!(is_item_id("a7k2x", 'a'));
    assert!(!is_item_id("a7k2", 'a'));
    assert!(!is_item_id("e7k2x", 'a'));
    assert!(!is_item_id("aA7k2", 'a'));
    assert_eq!(actor_id("Business  Analyst"), "BusinessAnalyst");

    let refs = tag_references(" hemp: my-site:outline/Pack#e3m9, my-site:process/Reserve story/Local ").unwrap();
    let names: Vec<String> = refs.iter().map(Reference::to_string).collect();
    assert_eq!(names, ["my-site:outline/Pack#e3m9", "my-site:process/Reserve"]);
    assert_eq!(tag_references("a comment about hemp: and more"), None);
}
