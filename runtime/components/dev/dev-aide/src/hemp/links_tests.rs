use super::*;

const REQUIREMENTS: &str = r#"<requirements>
    <requirement id="r2k9"><text>Orders over 500 need a second check.</text></requirement>
    <idea id="i4mm"><text>Pack by weight.</text>
        <link type="incorporates" ref="story/Fulfil#a7k2"/>
    </idea>
</requirements>
"#;

#[test]
fn a_link_is_written_only_where_the_registry_allows_it() {
    let to_activity = LinkTarget::Ref("story/Fulfil#a7k2".into());
    let added = add_link_text(REQUIREMENTS, "site", Some("r2k9"), "requires", &to_activity).unwrap();
    assert!(added.contains(
        r#"<requirement id="r2k9"><text>Orders over 500 need a second check.</text><link type="requires" ref="story/Fulfil#a7k2"/></requirement>"#
    ) || added.contains(r#"<link type="requires" ref="story/Fulfil#a7k2"/>"#));
    // a requirement does not incorporate: that is an idea's
    let refused = add_link_text(REQUIREMENTS, "site", Some("r2k9"), "incorporates", &to_activity).unwrap_err();
    assert!(refused.to_string().contains("only from idea"), "{refused}");
    // a requires link goes to an activity, not an actor or an outline
    let to_actor = LinkTarget::Ref("actors#Packer".into());
    assert!(add_link_text(REQUIREMENTS, "site", Some("r2k9"), "requires", &to_actor)
        .unwrap_err()
        .to_string()
        .contains("goes to activity"));
    // a type that takes ref does not take artifact
    let artifact = LinkTarget::Artifact("service:my.Services.pack#Shipment".into());
    assert!(add_link_text(REQUIREMENTS, "site", Some("r2k9"), "requires", &artifact).is_err());
    assert!(
        link_allowed("detail", "activity", &to_activity).is_err(),
        "an attribute, not a <link>"
    );
    assert!(link_allowed("nonsense", "activity", &to_activity)
        .unwrap_err()
        .to_string()
        .contains("no link type"));
    // an implements link from a process outline names a service, not an entity
    assert!(link_allowed("implements", "process-outline", &artifact).is_ok());
    assert!(link_allowed(
        "implements",
        "process-outline",
        &LinkTarget::Artifact("entity:mantle.order.OrderHeader".into())
    )
    .is_err());
    // a code link names a file of the component or of a crate's src/
    for (file, allowed) in [
        ("src/pack.rs", true),
        ("service/site/Text.js", true),
        ("crate://moqui-host/src/smtp.rs", true),
        ("crate://moqui-host/Cargo.toml", false),
        ("../other/src/pack.rs", false),
    ] {
        let target = LinkTarget::File(file.into());
        assert_eq!(
            link_allowed("code", "process-outline", &target).is_ok(),
            allowed,
            "{file}"
        );
    }
    // the same link twice is said; a reference with this component is written without it
    assert!(add_link_text(
        REQUIREMENTS,
        "site",
        Some("i4mm"),
        "incorporates",
        &LinkTarget::Ref("site:story/Fulfil#a7k2".into())
    )
    .unwrap_err()
    .to_string()
    .contains("there already"));
    let qualified = add_link_text(
        REQUIREMENTS,
        "site",
        Some("i4mm"),
        "incorporates",
        &LinkTarget::Ref("site:story/Fulfil#a2xp".into()),
    )
    .unwrap();
    assert!(qualified.contains(r#"<link type="incorporates" ref="story/Fulfil#a2xp"/>"#));
    // and taken out again
    let removed = remove_link_text(
        &qualified,
        "site",
        Some("i4mm"),
        "incorporates",
        &LinkTarget::Ref("story/Fulfil#a2xp".into()),
    )
    .unwrap();
    assert_eq!(removed, REQUIREMENTS);
}

#[test]
fn the_objectives_of_an_activity_are_set_in_the_business_case() {
    let case = r#"<business-case title="Why">
    <objective id="o1aa" priority="high"><text>Ship the same day.</text>
        <link type="objective" ref="story/Fulfil#a2xp"/>
        <objective id="o2bb"><text>Pack fast.</text></objective>
    </objective>
    <objective id="o3cc"><text>Few returns.</text></objective>
</business-case>
"#;
    let activity = Reference::parse("site:story/Fulfil#a7k2").unwrap();
    let set = set_objectives_text(case, "site", &activity, &["o2bb".into(), "o3cc".into()]).unwrap();
    assert_eq!(set.matches(r#"ref="story/Fulfil#a7k2""#).count(), 2);
    assert!(
        set.contains(r#"ref="story/Fulfil#a2xp""#),
        "another activity's link stays"
    );
    let none = set_objectives_text(&set, "site", &activity, &[]).unwrap();
    assert!(
        !none.contains("a7k2") && none.contains(r#"ref="story/Fulfil#a2xp""#),
        "{none}"
    );
    assert!(set_objectives_text(case, "site", &activity, &["o9zz".into()]).is_err());
}

#[test]
fn a_tag_or_a_boards_link_to_a_moved_file_is_rewritten() {
    let mut remap = Remap::default();
    remap.add(
        Reference::parse("site:outline/Pack").unwrap(),
        Reference::parse("site:outline/Packing").unwrap(),
    );
    let screen = "<!-- hemp: site:outline/Pack, site:outline/Pack#e3m9 other:outline/Pack -->\n<screen/>\n";
    assert_eq!(
        rewrite_tokens(screen, &remap).unwrap(),
        "<!-- hemp: site:outline/Packing, site:outline/Packing#e3m9 other:outline/Pack -->\n<screen/>\n"
    );
    let rust = "// hemp: site:outline/Pack#e3m9\nfn pack() {}\n// hemp: site:outline/PackAll\n";
    assert_eq!(
        rewrite_tokens(rust, &remap).unwrap(),
        "// hemp: site:outline/Packing#e3m9\nfn pack() {}\n// hemp: site:outline/PackAll\n"
    );
    let board = r#"{"elements":[{"link":"hemp:site:outline/Pack#e3m9"},{"link":"artifact:screen:x"}]}"#;
    assert_eq!(
        rewrite_tokens(board, &remap).unwrap(),
        r#"{"elements":[{"link":"hemp:site:outline/Packing#e3m9"},{"link":"artifact:screen:x"}]}"#
    );
    assert_eq!(rewrite_tokens("// hemp: other:outline/Pack\n", &remap), None);
}

/// The tags of a component's own files are what the index reads: a page's, not a plan's, a README's, a code sample's or a
/// generated style sheet's. A rename rewrites those alone.
#[test]
fn the_tags_of_a_page_are_those_the_index_reads() {
    let tag = "<!-- hemp: site:story/Fulfil -->";
    let page = format!("# Packing\r\n{tag}\n\n```\n{tag}\n```\n\n    {tag}\n\nhemp: site:story/Fulfil\n");
    let base = std::env::temp_dir().join(format!("dev-aide-tags-{}", std::process::id()));
    for (file, text) in [
        ("docs/screen/Packing.md", page.as_str()),
        ("docs/plans/Next.md", tag),
        ("README.md", tag),
        ("css/site.css", "/* hemp: site:story/Fulfil */\n"),
        ("css/site.min.css", "/* hemp: site:story/Fulfil */\n"),
        ("docs/None.md", "# None\n"),
    ] {
        let path = base.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let mut found: Vec<String> = scan_tags(&base, &base.join("hemp"))
        .iter()
        .map(|path| path.strip_prefix(&base).unwrap().to_string_lossy().replace('\\', "/"))
        .collect();
    std::fs::remove_dir_all(&base).unwrap();
    found.sort();
    assert_eq!(found, ["css/site.css", "docs/screen/Packing.md"]);
    let tags = crate::hemp::read::file_tags("docs/screen/Packing.md", &page);
    assert_eq!(tags, [(2, "site:story/Fulfil".to_string())]);
    let mut remap = Remap::default();
    remap.add(
        Reference::parse("site:story/Fulfil").unwrap(),
        Reference::parse("site:story/Pack").unwrap(),
    );
    assert_eq!(
        rewrite_tags("docs/screen/Packing.md", &page, &remap).unwrap(),
        page.replacen("site:story/Fulfil", "site:story/Pack", 1)
    );
    assert_eq!(
        rewrite_tags("docs/Tags.md", &format!("```\n{tag}\n```\n"), &remap),
        None
    );
}

#[test]
fn an_overlap_names_only_an_upstream_components_artifact() {
    let sites = vec!["my-site".to_string()];
    assert_eq!(
        component_in_id("screen:component://my-site/screen/MySite/Pack.xml"),
        Some("my-site")
    );
    assert_eq!(
        component_in_id("form:component://mantle/screen/Order.xml#OrderForm"),
        Some("mantle")
    );
    assert_eq!(component_in_id("service:mantle.order.OrderServices.place#Order"), None);
    let refused = refuse_site_existing(
        "screen:component://my-site/screen/MySite/Pack.xml",
        Some("my-site"),
        &sites,
    )
    .unwrap_err()
    .to_string();
    assert!(refused.contains("of the site component my-site"), "{refused}");
    assert!(refuse_site_existing("screen:component://mantle/screen/Order.xml", Some("mantle"), &sites).is_ok());
    // a service with no index to say its component is not refused: with the index built its row names it
    assert!(refuse_site_existing("service:mysite.PackServices.pack#Shipment", None, &sites).is_ok());
}

#[test]
fn a_built_for_type_is_left_to_the_built_for_services() {
    for name in ["implements", "prototype", "spec", "code"] {
        let err = refuse_built_type(name, "link#HempBuilt").unwrap_err().to_string();
        assert!(err.contains("use link#HempBuilt"), "{err}");
    }
    for name in ["designs", "maps", "existing", "requires", "analysed"] {
        assert!(refuse_built_type(name, "link#HempBuilt").is_ok(), "{name}");
    }
}
