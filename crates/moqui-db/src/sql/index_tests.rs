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

//! What an `index` element can say, per database, and which foreign keys get an index of their own.

use std::path::Path;

use moqui_lib::node::MNode;

use super::*;
use crate::dialect::{Dialect, Dialects};
use crate::model::EntityModel;

fn load(entities: &str) -> Result<(EntityModel, Dialects), Error> {
    let conf = MNode::parse_file(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"),
    )
    .unwrap();
    let document = MNode::parse_text("indexes", entities).unwrap();
    Ok((EntityModel::load(&conf, &[document])?, Dialects::load(&conf).unwrap()))
}

fn period(index: &str) -> String {
    format!(
        r#"<entities><entity entity-name="Period" package="test">
            <field name="periodId" type="id" is-pk="true"/>
            <field name="partyId" type="id"/>
            <field name="roleId" type="id-long"/>
            <field name="thruDate" type="date-time"/>
            <field name="sequenceNum" type="number-integer"/>
            {index}</entity></entities>"#
    )
}

fn index_sql(index: &str, database: &str) -> String {
    let (model, dialects) = load(&period(index)).unwrap();
    let entity = model.entity("test.Period").unwrap();
    create_index(entity, &entity.indexes[0], dialects.get(database).unwrap()).unwrap()
}

#[test]
fn an_index_option_is_written_where_the_database_has_it() {
    let nulls = r#"<index name="I" unique="true" nulls-equal="true"><index-field name="partyId"/><index-field name="roleId"/></index>"#;
    assert_eq!(
        index_sql(nulls, "postgres"),
        "CREATE UNIQUE INDEX \"i\" ON \"period\" (\"party_id\", \"role_id\") NULLS NOT DISTINCT"
    );
    assert_eq!(
        index_sql(nulls, "mysql8"),
        "CREATE UNIQUE INDEX `I` ON `PERIOD` (`PARTY_ID`, `ROLE_ID`)"
    );

    let open = r#"<index name="I" unique="true"><index-field name="partyId"/><include-field name="roleId"/>
        <econdition field-name="thruDate" operator="is-null"/><econdition field-name="roleId" operator="not-equals" value="it's"/></index>"#;
    assert_eq!(
        index_sql(open, "postgres"),
        "CREATE UNIQUE INDEX \"i\" ON \"period\" (\"party_id\") INCLUDE (\"role_id\") \
         WHERE \"thru_date\" IS NULL AND \"role_id\" <> 'it''s'"
    );
    // over every row, unique would refuse the rows the condition leaves out
    assert_eq!(index_sql(open, "mysql8"), "CREATE INDEX `I` ON `PERIOD` (`PARTY_ID`)");

    let descending =
        r#"<index name="I"><index-field name="partyId"/><index-field name="thruDate" descending="true"/></index>"#;
    assert_eq!(
        index_sql(descending, "postgres"),
        "CREATE INDEX \"i\" ON \"period\" (\"party_id\", \"thru_date\" DESC)"
    );
    let brin = r#"<index name="I" method="brin"><index-field name="thruDate"/></index>"#;
    assert_eq!(
        index_sql(brin, "postgres"),
        "CREATE INDEX \"i\" ON \"period\" USING brin (\"thru_date\")"
    );
    assert_eq!(index_sql(brin, "mysql8"), "CREATE INDEX `I` ON `PERIOD` (`THRU_DATE`)");
}

#[test]
fn an_entity_with_an_index_that_cannot_be_made_is_left_out() {
    for (index, reason) in [
        (
            r#"<index name="I" nulls-equal="true"><index-field name="partyId"/></index>"#,
            "not unique",
        ),
        (
            r#"<index name="I" method="hash"><index-field name="partyId"/></index>"#,
            "btree, brin or gin",
        ),
        (
            r#"<index name="I" method="brin" unique="true"><index-field name="partyId"/></index>"#,
            "is brin or gin",
        ),
        (
            r#"<index name="I"><index-field name="partyId"/><econdition field-name="thruDate" operator="less" value="1"/></index>"#,
            "operator must be",
        ),
        (
            r#"<index name="I"><index-field name="partyId"/><econdition field-name="thruDate"/></index>"#,
            "needs a value",
        ),
        (
            r#"<index name="I"><index-field name="partyId"/><econdition field-name="roleId" value="a\b"/></index>"#,
            "plain literal",
        ),
    ] {
        // logged and left out, as any definition that cannot be read; the rest of the model loads
        let document = MNode::parse_text("indexes", &period(index)).unwrap();
        let entity = document.first_named("entity").unwrap();
        let err = crate::model::parse_index(&entity.first_named("index").unwrap()).unwrap_err();
        assert!(err.to_string().contains(reason), "{index}: {err}");
        let (model, _) = load(&period(index)).unwrap();
        assert!(model.entity("test.Period").is_err(), "{index}");
    }
}

/// A foreign key's index is left out when the key, a declared index or another foreign key's index starts with the same
/// columns in the same order.
#[test]
fn a_foreign_key_another_index_covers_gets_none_of_its_own() {
    let (model, dialects) = load(
        r#"<entities>
        <entity entity-name="A" package="test"><field name="aId" type="id" is-pk="true"/></entity>
        <entity entity-name="B" package="test"><field name="aId" type="id" is-pk="true"/>
            <field name="bId" type="id" is-pk="true"/></entity>
        <entity entity-name="C" package="test">
            <field name="aId" type="id" is-pk="true"/><field name="cId" type="id" is-pk="true"/>
            <field name="declaredId" type="id"/><field name="secondId" type="id"/><field name="partialId" type="id"/>
            <field name="pairId" type="id"/><field name="bId" type="id"/>
            <relationship type="one" related="test.A"/>
            <relationship type="one" title="Declared" related="test.A"><key-map field-name="declaredId"/></relationship>
            <relationship type="one" title="Second" related="test.A"><key-map field-name="secondId"/></relationship>
            <relationship type="one" title="Partial" related="test.A"><key-map field-name="partialId"/></relationship>
            <relationship type="one" title="Pair" related="test.A"><key-map field-name="pairId"/></relationship>
            <relationship type="one" title="Both" related="test.B"><key-map field-name="pairId" related="aId"/>
                <key-map field-name="bId"/></relationship>
            <relationship type="one" title="Again" related="test.A"><key-map field-name="partialId"/></relationship>
            <index name="C_DECLARED"><index-field name="declaredId"/><index-field name="secondId"/></index>
            <index name="C_PARTIAL"><index-field name="partialId"/><econdition field-name="bId" operator="is-null"/></index>
        </entity></entities>"#,
    )
    .unwrap();
    let entity = model.entity("test.C").unwrap();
    let mut postgres = dialects.get("postgres").unwrap().clone();
    let titles = |dialect: &Dialect| -> Vec<String> {
        foreign_key_indexes(entity, dialect)
            .iter()
            .map(|relationship| relationship.title.clone().unwrap_or_default())
            .collect()
    };
    // aId leads the key and declaredId an index; the pair's index serves pairId; a partial index serves no key, and the
    // first of two keys on one column has the index
    assert_eq!(titles(&postgres), ["Second", "Partial", "Both"]);
    postgres.use_foreign_key_indexes = false;
    assert!(titles(&postgres).is_empty());
}

/// Every foreign key of the framework's model still has an index that starts with its columns.
#[test]
fn every_framework_foreign_key_is_still_indexed() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework");
    let conf = MNode::parse_file(root.join("conf/MoquiDefaultConf.xml")).unwrap();
    let model = EntityModel::load_directory(&conf, &root.join("entity")).unwrap();
    let dialects = Dialects::load(&conf).unwrap();
    let postgres = dialects.get("postgres").unwrap();
    let (mut keys, mut made) = (0, 0);
    for entity in model.entities().iter().filter(|entity| !entity.is_view) {
        let own = foreign_key_indexes(entity, postgres);
        made += own.len();
        let columns = |relationship: &crate::model::Relationship| -> Vec<String> {
            relationship
                .key_pairs
                .iter()
                .map(|(source, _)| source.clone())
                .collect()
        };
        for relationship in &entity.relationships {
            if relationship.is_auto_reverse || relationship.relationship_type != "one" {
                continue;
            }
            keys += 1;
            let wanted = columns(relationship);
            let pk: Vec<String> = entity.pk_field_names().into_iter().map(String::from).collect();
            let covered = pk.starts_with(&wanted)
                || entity.indexes.iter().any(|index| index.fields.starts_with(&wanted))
                || own.iter().any(|other| columns(other).starts_with(&wanted));
            assert!(covered, "{} {}", entity.full_name, relationship.name);
        }
    }
    assert!(made < keys, "{made} of {keys}");
}

#[test]
fn the_online_forms_follow_the_statements_they_are_made_from() {
    let (_, dialects) = load(&period("")).unwrap();
    let postgres = dialects.get("postgres").unwrap();
    assert_eq!(
        online_create_index("CREATE UNIQUE INDEX \"i\" ON \"T\" (\"A\") NULLS NOT DISTINCT", true),
        "CREATE UNIQUE INDEX CONCURRENTLY IF NOT EXISTS \"i\" ON \"T\" (\"A\") NULLS NOT DISTINCT"
    );
    assert_eq!(
        online_create_index("CREATE INDEX IF NOT EXISTS \"i\" ON \"T\" (\"A\")", true),
        "CREATE INDEX CONCURRENTLY IF NOT EXISTS \"i\" ON \"T\" (\"A\")"
    );
    let [add, validate] = online_foreign_key("ALTER TABLE \"t\" ADD CONSTRAINT \"k\" X", postgres, "t", "k");
    assert_eq!(add, "ALTER TABLE \"t\" ADD CONSTRAINT \"k\" X NOT VALID");
    assert_eq!(validate, "ALTER TABLE \"t\" VALIDATE CONSTRAINT \"k\"");
}
