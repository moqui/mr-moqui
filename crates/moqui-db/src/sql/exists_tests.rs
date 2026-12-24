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

//! The statements of a find or a write that holds a row as the record it names is held ([`Condition::Exists`]), plain
//! and on a member of a view ([`Condition::of_member`]).

use std::path::Path;
use std::sync::Arc;

use moqui_lib::node::MNode;
use moqui_lib::object::Value;

use super::*;
use crate::dialect::{Dialect, Dialects};
use crate::model::EntityModel;
use crate::sql::{delete, select, select_view, LimitOffset, PlainValues, Statement};

const ENTITIES: &str = r#"<entities>
    <entity entity-name="Group" package="t" no-update-stamp="true">
        <field name="groupId" type="id" is-pk="true"/>
        <field name="ownerId" type="id"/>
    </entity>
    <entity entity-name="Order" package="t" no-update-stamp="true">
        <field name="orderId" type="id" is-pk="true"/>
        <field name="groupId" type="id"/>
        <field name="ownerId" type="id"/>
        <field name="extra" type="json"/>
    </entity>
    <entity entity-name="Part" package="t" no-update-stamp="true">
        <field name="partId" type="id" is-pk="true"/>
        <field name="orderId" type="id"/>
        <field name="quantity" type="number-integer"/>
    </entity>
    <entity entity-name="Note" package="t" no-update-stamp="true">
        <field name="noteId" type="id" is-pk="true"/>
        <field name="partId" type="id"/>
        <field name="orderId" type="id"/>
    </entity>
    <view-entity entity-name="NoteAndPart" package="t">
        <member-entity entity-alias="N" entity-name="t.Note"/>
        <member-entity entity-alias="P" entity-name="t.Part" join-from-alias="N"><key-map field-name="partId"/></member-entity>
        <alias entity-alias="N" name="noteId"/>
        <alias entity-alias="P" name="quantity"/>
    </view-entity>
    <view-entity entity-name="NoteAndMaybePart" package="t">
        <member-entity entity-alias="N" entity-name="t.Note"/>
        <member-entity entity-alias="P" entity-name="t.Part" join-from-alias="N" join-optional="true">
            <key-map field-name="partId"/></member-entity>
        <alias entity-alias="N" name="noteId"/>
        <alias entity-alias="P" name="quantity"/>
    </view-entity>
    <view-entity entity-name="OrderQuantity" package="t">
        <member-entity entity-alias="O" entity-name="t.Order"/>
        <member-entity entity-alias="P" entity-name="t.Part" join-from-alias="O" join-optional="true" sub-select="true">
            <key-map field-name="orderId"/></member-entity>
        <alias entity-alias="O" name="orderId"/>
        <alias entity-alias="P" name="quantity" function="sum"/>
    </view-entity>
    <view-entity entity-name="OrderAndPart" package="t">
        <member-entity entity-alias="O" entity-name="t.Order"/>
        <member-entity entity-alias="P" entity-name="t.Part" join-from-alias="O" sub-select="true">
            <key-map field-name="orderId"/></member-entity>
        <alias entity-alias="O" name="orderId"/>
        <alias entity-alias="P" name="partId"/>
        <alias entity-alias="P" name="partOrderId" field="orderId"/>
    </view-entity>
</entities>"#;

fn load() -> (Arc<EntityModel>, Dialect) {
    let conf = MNode::parse_file(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"),
    )
    .unwrap();
    let document = MNode::parse_text("exists", ENTITIES).unwrap();
    let model = EntityModel::load(&conf, &[document]).unwrap();
    assert!(model.problems().is_empty(), "{:?}", model.problems());
    let dialects = Dialects::load(&conf).unwrap();
    (Arc::new(model), dialects.get("postgres").unwrap().clone())
}

/// The record of `entity` that `field` names, with `condition`.
fn record(model: &Arc<EntityModel>, entity: &str, field: &str, condition: Condition) -> Condition {
    let keys = vec![(FieldRef::new(field), field.to_string())];
    Exists::new(Arc::clone(model), entity, keys, condition).into()
}

fn owned(owner: &str) -> Condition {
    Condition::equals("ownerId", Value::string(owner))
}

fn text(statement: &Statement) -> String {
    statement.sql.replace('"', "")
}

fn view_text(model: &EntityModel, dialect: &Dialect, view: &str, condition: &Condition) -> String {
    let values = PlainValues { now: Value::Null };
    let view = model.entity(view).unwrap();
    let statement = select_view(
        view,
        model,
        dialect,
        &values,
        Some(condition),
        &[],
        LimitOffset::default(),
    )
    .unwrap();
    assert_eq!(statement.params, [Value::string("ME")]);
    text(&statement)
}

#[test]
fn a_row_is_held_by_the_record_it_names() {
    let (model, postgres) = load();
    let part = model.entity("t.Part").unwrap();
    let held = Condition::and(vec![
        Condition::equals("quantity", Value::I64(3)),
        record(&model, "t.Order", "orderId", owned("ME")),
    ]);
    let find = select(
        part,
        &postgres,
        &[FieldRef::new("partId")],
        Some(&held),
        &[],
        LimitOffset::default(),
    )
    .unwrap();
    let exists = "EXISTS (SELECT 1 FROM order held_1 WHERE held_1.order_id = part.order_id AND held_1.owner_id = ?))";
    let sql = text(&find);
    assert!(sql.ends_with(exists), "{sql}");
    assert_eq!(find.params, [Value::I64(3), Value::string("ME")]);
    let sql = text(&delete(part, &postgres, Some(&held)).unwrap());
    assert!(sql.starts_with("DELETE FROM ") && sql.ends_with(exists), "{sql}");
}

/// A key of a json field of the record is one of its own columns, whatever the row's table has.
#[test]
fn a_record_is_held_by_a_key_of_its_json_field() {
    let (model, postgres) = load();
    let held = record(
        &model,
        "t.Order",
        "orderId",
        Condition::equals("extra.owner", Value::string("ME")),
    );
    let view = model.entity("t.NoteAndPart").unwrap();
    let values = PlainValues { now: Value::Null };
    let held = Condition::of_member("P", held);
    let page = LimitOffset::default();
    let statement = select_view(view, &model, &postgres, &values, Some(&held), &[], page).unwrap();
    let sql = text(&statement);
    assert!(sql.contains("held_1.extra") && !sql.contains("p.extra"), "{sql}");
}

/// A chain: each record is named by the one before it, with an alias of its own.
#[test]
fn a_chain_of_records_is_one_condition_in_another() {
    let (model, postgres) = load();
    let of_group = record(&model, "t.Group", "groupId", owned("ME"));
    let held = record(&model, "t.Order", "orderId", of_group);
    assert_eq!(held.exists_entities(), ["t.Order", "t.Group"]);
    let part = model.entity("t.Part").unwrap();
    let find = select(
        part,
        &postgres,
        &[FieldRef::new("partId")],
        Some(&held),
        &[],
        LimitOffset::default(),
    )
    .unwrap();
    let sql = text(&find);
    assert!(
        sql.contains("held_1.order_id = part.order_id AND EXISTS (SELECT 1 FROM ")
            && sql.ends_with(" held_2 WHERE held_2.group_id = held_1.group_id AND held_2.owner_id = ?))"),
        "{sql}"
    );
}

/// The condition of a member the view always has is in the `WHERE`, that of one it may not have in the join, so the main
/// row stays, and that of a sub-select inside it, before the sum.
#[test]
fn a_member_is_held_where_it_is_read() {
    let (model, postgres) = load();
    let held = Condition::of_member("P", record(&model, "t.Order", "orderId", owned("ME")));
    let exists = "EXISTS (SELECT 1 FROM order held_1 WHERE held_1.order_id = p.order_id AND held_1.owner_id = ?)";

    let sql = view_text(&model, &postgres, "t.NoteAndPart", &held);
    assert!(sql.ends_with(&format!(" WHERE {exists}")), "{sql}");

    let sql = view_text(&model, &postgres, "t.NoteAndMaybePart", &held);
    assert!(
        sql.contains(&format!("p ON n.part_id = p.part_id AND {exists}")) && !sql.contains(&format!(" WHERE {exists}")),
        "{sql}"
    );

    let sql = view_text(&model, &postgres, "t.OrderQuantity", &held);
    let inside = sql.find("EXISTS").unwrap();
    assert!(inside < sql.find(" ON ").unwrap(), "{sql}");
}

/// A condition of several keys is in the statement once: inside a sub-select that has all of them, else outside.
#[test]
fn a_condition_of_two_keys_moves_into_a_sub_select_whole_or_stays() {
    let (model, postgres) = load();
    let noted = |order: &str| -> Condition {
        let keys = vec![
            (FieldRef::new(order), "orderId".to_string()),
            (FieldRef::new("partId"), "partId".to_string()),
        ];
        Exists::new(
            Arc::clone(&model),
            "t.Note",
            keys,
            Condition::equals("noteId", Value::string("ME")),
        )
        .into()
    };
    let place = |condition: &Condition| {
        let sql = view_text(&model, &postgres, "t.OrderAndPart", condition);
        assert_eq!(sql.matches("EXISTS").count(), 1, "{sql}");
        let (joined, _) = sql.split_once(" ON ").unwrap();
        if joined.contains("EXISTS") {
            "inside"
        } else {
            "outside"
        }
    };
    assert_eq!(place(&noted("partOrderId")), "inside");
    assert_eq!(place(&noted("orderId")), "outside");
    let either = Condition::Or(vec![noted("orderId"), Condition::IsNull(FieldRef::new("partId"))]);
    assert_eq!(place(&either), "outside");
}

#[test]
fn a_condition_on_the_fields_of_a_row_has_those_that_name_its_records() {
    let (model, _) = load();
    let held = record(&model, "t.Order", "orderId", owned("ME"));
    let mut names = Vec::new();
    held.visit_fields(&mut |field: &FieldRef| names.push(field.name.clone()));
    assert_eq!(names, ["orderId"]);
    let renamed = held.map_fields(&mut |field: FieldRef| FieldRef::aliased("P", field.name));
    let mut aliases = Vec::new();
    renamed.visit_fields(&mut |field: &FieldRef| aliases.push(field.entity_alias.clone()));
    assert_eq!(aliases, [Some("P".to_string())]);
}
