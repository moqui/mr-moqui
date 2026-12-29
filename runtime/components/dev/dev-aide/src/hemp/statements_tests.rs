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

//! Data Statements and Add to data model on texts (plans/archive/Dev-HEMP.md §7.3). The tags are built from `TAG`, so
//! that the index's line scan of this file does not read them as Dev AIDE's own.

use std::path::PathBuf;

use super::*;

const TAG: &str = concat!("hemp", ":");

fn ids(values: &[&str]) -> Vec<String> {
    values.iter().map(|value| (*value).to_string()).collect()
}

#[test]
fn a_concept_holds_statements_with_their_activities() {
    let concept = new_concept_text("Contact Mechanism", "How a party is reached.").unwrap();
    assert!(
        concept.contains(r#"<data-concept title="Contact Mechanism""#),
        "{concept}"
    );
    assert!(
        concept.contains("<description>How a party is reached.</description>"),
        "{concept}"
    );
    let one = add_statement_text(
        &concept,
        "site",
        "d1aaa",
        "Party has zero to many Contact Mechanisms.",
        None,
        &ids(&["site:story/Fulfil#a1aaa", "other:story/Ship#a2bbb"]),
    )
    .unwrap();
    assert!(
        one.contains(
            r#"    <statement id="d1aaa">
        <text>Party has zero to many Contact Mechanisms.</text>
        <link type="designs" ref="story/Fulfil#a1aaa"/>
        <link type="designs" ref="other:story/Ship#a2bbb"/>
    </statement>"#
        ),
        "{one}"
    );
    let two = add_statement_text(&one, "site", "d2bbb", "Contact Mechanism is of one type.", None, &[]).unwrap();
    let first = add_statement_text(&two, "site", "d3ccc", "Party has a name.", Some("d1aaa"), &[]).unwrap();
    let read = statements_of(&outline_of(&first).unwrap(), "site");
    assert_eq!(
        read.iter().map(|s| s.id.as_str()).collect::<Vec<_>>(),
        ["d1aaa", "d3ccc", "d2bbb"]
    );
    assert_eq!(
        read[0].designs,
        ids(&["site:story/Fulfil#a1aaa", "other:story/Ship#a2bbb"])
    );
    assert!(add_statement_text(&first, "site", "d4ddd", "  ", None, &[]).is_err());
    assert!(new_concept_text(" ", "").is_err());
}

#[test]
fn a_concept_path_is_named_in_its_directory() {
    assert_eq!(concept_path("Party").unwrap(), "data-statement/Party.xml");
    assert_eq!(
        concept_path("data-statement/Party").unwrap(),
        "data-statement/Party.xml"
    );
    assert_eq!(
        concept_path("site:data-statement/Party").unwrap(),
        "data-statement/Party.xml"
    );
    assert!(concept_path("../Party").is_err());
}

const LOCATION: &str = "component://site/entity/SiteEntities.xml";

#[test]
fn a_new_entity_is_made_with_its_field() {
    let made = data_model_text(
        None,
        LOCATION,
        "site.pack.Pack",
        Some(("packId", "id")),
        &Place::Missing,
    )
    .unwrap();
    assert!(
        made.text.contains(
            r#"    <entity entity-name="Pack" package="site.pack">
        <field name="packId" type="id"/>
    </entity>"#
        ),
        "{}",
        made.text
    );
    assert_eq!(made.target, "field:site.pack.Pack.packId");
    let bare = data_model_text(None, LOCATION, "site.pack.Pack", None, &Place::Missing).unwrap();
    assert_eq!(bare.target, "entity:site.pack.Pack");
    assert!(data_model_text(None, LOCATION, "Pack", None, &Place::Missing).is_err());
}

#[test]
fn an_upstream_entity_is_extended_in_the_component() {
    let place = Place::Upstream {
        fields: ids(&["partyId", "partyTypeEnumId"]),
    };
    let made = data_model_text(None, LOCATION, "mantle.party.Party", None, &place).unwrap();
    assert!(
        made.text
            .contains(r#"<extend-entity entity-name="Party" package="mantle.party"/>"#),
        "{}",
        made.text
    );
    assert_eq!(made.target, format!("extend-entity:{LOCATION}#mantle.party.Party"));
    // the field goes in the extension there already, and an upstream field of its own is refused
    let field = data_model_text(
        Some(&made.text),
        LOCATION,
        "mantle.party.Party",
        Some(("nickname", "")),
        &place,
    )
    .unwrap();
    assert!(
        field.text.contains(
            r#"    <extend-entity entity-name="Party" package="mantle.party">
        <field name="nickname" type="text-medium"/>
    </extend-entity>"#
        ),
        "{}",
        field.text
    );
    assert_eq!(field.target, "field:mantle.party.Party.nickname");
    assert_eq!(field.text.matches("<extend-entity").count(), 1);
    let err = data_model_text(
        Some(&field.text),
        LOCATION,
        "mantle.party.Party",
        Some(("partyTypeEnumId", "")),
        &place,
    )
    .unwrap_err()
    .to_string();
    assert!(err.contains("upstream entity"), "{err}");
    // a field the extension has already is linked as it is
    let again = data_model_text(
        Some(&field.text),
        LOCATION,
        "mantle.party.Party",
        Some(("nickname", "")),
        &place,
    )
    .unwrap();
    assert_eq!(again.text, field.text);
    assert!(again.made.is_empty());
}

#[test]
fn add_to_data_model_writes_the_link_and_the_tag_together() {
    let set = Set {
        component: "site".into(),
        root_id: "r".into(),
        root_path: PathBuf::from("/nowhere"),
        dir: "site".into(),
        site: true,
        own: true,
        indexed: false,
        has_hemp: true,
    };
    let concept = add_statement_text(
        &new_concept_text("Party", "").unwrap(),
        "site",
        "d1aaa",
        "Party has a nickname.",
        None,
        &[],
    )
    .unwrap();
    let place = Place::Upstream { fields: Vec::new() };
    let made = data_model_text(None, LOCATION, "mantle.party.Party", Some(("nickname", "")), &place).unwrap();
    let hemp = Text {
        root_id: "r".into(),
        relative: "site/hemp/data-statement/Party.xml".into(),
        base: Some("h".into()),
        text: concept,
    };
    let target = Text {
        root_id: "r".into(),
        relative: "site/entity/SiteEntities.xml".into(),
        base: None,
        text: made.text,
    };
    let design = built::Design {
        set: &set,
        path: "data-statement/Party.xml".into(),
        id: Some("d1aaa".into()),
    };
    let changes = built::plan(
        &hemp,
        "site",
        Some("d1aaa"),
        "implements",
        &Built::Artifact(made.target.clone()),
        &target,
        None,
        &design.reference(),
    )
    .unwrap();
    assert_eq!(changes.len(), 2);
    let statement = changes[0].text.as_deref().unwrap();
    assert!(
        statement.contains(r#"<link type="implements" artifact="field:mantle.party.Party.nickname"/>"#),
        "{statement}"
    );
    assert!(changes[1].base_hash.is_none(), "the entities file is made");
    let entities = changes[1].text.as_deref().unwrap();
    assert!(
        entities.contains(&format!(
            "        <!-- {TAG} site:data-statement/Party#d1aaa -->\n        <field name=\"nickname\""
        )),
        "{entities}"
    );
}

#[test]
fn a_url_query_value_keeps_an_artifact_id_readable() {
    assert_eq!(urlencoding("entity:mantle.party.Party"), "entity:mantle.party.Party");
    assert_eq!(urlencoding("a b&c#d"), "a%20b%26c%23d");
}

#[test]
fn entity_names_field_types_and_view_entities_are_checked() {
    assert!(check_entity_name("my.site.Pack").is_ok());
    assert!(check_entity_name("Pack").is_err());
    assert!(check_entity_name("my.site.Pa ck").is_err());
    assert!(check_entity_name("my..Pack").is_err());
    assert!(check_field_type("").is_ok() && check_field_type("date-time").is_ok());
    assert!(check_field_type("varchar(20)").is_err());
    let view = r#"<entities>
    <view-entity entity-name="PackView" package="site.pack"><member-entity entity-alias="P" entity-name="site.pack.Pack"/></view-entity>
</entities>
"#;
    let linked = data_model_text(Some(view), LOCATION, "site.pack.PackView", None, &Place::Own).unwrap();
    assert_eq!(linked.target, "entity:site.pack.PackView");
    assert_eq!(linked.text, view);
    let err = data_model_text(Some(view), LOCATION, "site.pack.PackView", Some(("x", "")), &Place::Own)
        .unwrap_err()
        .to_string();
    assert!(err.contains("is a view entity"), "{err}");
}
