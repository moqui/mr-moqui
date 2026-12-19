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

//! The statements of a `type="vector"` field, and what the model refuses of one.

use std::path::Path;

use moqui_lib::node::MNode;

use super::*;
use crate::dialect::Dialects;
use crate::model::EntityModel;
use crate::sql::{select, LimitOffset};

fn load(entities: &str) -> Result<(EntityModel, Dialects), Error> {
    let conf = MNode::parse_file(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../runtime/components/base/framework/conf/MoquiDefaultConf.xml"),
    )
    .unwrap();
    let document = MNode::parse_text("vectors", entities).unwrap();
    Ok((EntityModel::load(&conf, &[document])?, Dialects::load(&conf).unwrap()))
}

fn note(extra: &str) -> String {
    format!(
        r#"<entities><entity entity-name="Note" package="test">
            <field name="noteId" type="id" is-pk="true"/>
            <field name="title" type="text-medium"/>
            <field name="body" type="text-long"/>
            <field name="secret" type="text-medium" encrypt="true"/>
            <field name="amount" type="number-integer"/>
            {extra}</entity></entities>"#
    )
}

const FILLED: &str = r#"<field name="embedding" type="vector" embed-from="title, body"/>
    <field name="shape" type="vector" embed-profile="small" vector-index="none"/>"#;

fn refusal(extra: &str) -> String {
    match load(&note(extra)) {
        Ok((model, _)) if model.entity("test.Note").is_ok() => String::from("loaded"),
        Ok((model, _)) => model.problems().join("; "),
        Err(error) => error.to_string(),
    }
}

#[test]
fn a_vector_field_is_not_among_the_fields_and_no_select_reads_it() {
    let (model, dialects) = load(&note(FILLED)).unwrap();
    assert!(model.problems().is_empty(), "{:?}", model.problems());
    let entity = model.entity("test.Note").unwrap();
    let postgres = dialects.get("postgres").unwrap();
    assert!(entity.field("embedding").is_none());
    let embedding = entity.vector("embedding").unwrap();
    assert_eq!(embedding.column_name, "EMBEDDING");
    assert_eq!(embedding.profile, "default");
    assert_eq!(embedding.embed_from, ["title", "body"]);
    assert!(embedding.index && embedding.framework_filled());
    let shape = entity.vector("shape").unwrap();
    assert_eq!(shape.profile, "small");
    assert!(!shape.index && !shape.framework_filled());

    // every field by name: a star would read the vectors too
    let all = select(entity, postgres, &[], None, &[], LimitOffset::default()).unwrap();
    assert!(all.sql.starts_with("SELECT \"note_id\""), "{}", all.sql);
    assert!(!all.sql.contains('*') && !all.sql.contains("embedding"), "{}", all.sql);
}

#[test]
fn what_a_vector_field_may_not_say_is_refused_by_name() {
    for (extra, expected) in [
        (r#"<field name="v" type="vector" is-pk="true"/>"#, "is-pk"),
        (r#"<field name="v" type="vector" encrypt="true"/>"#, "encrypt"),
        (
            r#"<field name="v" type="vector" enable-audit-log="true"/>"#,
            "enable-audit-log",
        ),
        (
            r#"<field name="v" type="vector" vector-index="ivfflat"/>"#,
            "vector-index",
        ),
        (
            r#"<field name="v" type="vector" embed-profile="a b"/>"#,
            "embed-profile",
        ),
        (r#"<field name="v" type="vector" embed-from="missing"/>"#, "missing"),
        (r#"<field name="v" type="vector" embed-from="secret"/>"#, "secret"),
        (r#"<field name="v" type="vector" embed-from="amount"/>"#, "amount"),
        (
            r#"<field name="title2" type="text-medium" embed-from="title"/>"#,
            "embed-from",
        ),
        (r#"<field name="v" type="vector"/><field name="v" type="vector"/>"#, "v"),
    ] {
        let message = refusal(extra);
        assert!(message != "loaded" && message.contains(expected), "{extra}: {message}");
    }
}

#[test]
fn the_columns_and_indexes_of_a_vector_field() {
    let (model, dialects) = load(&note(FILLED)).unwrap();
    let entity = model.entity("test.Note").unwrap();
    let postgres = dialects.get("postgres").unwrap();
    let embedding = entity.vector("embedding").unwrap();
    let shape = entity.vector("shape").unwrap();

    assert_eq!(
        VectorColumns::of(embedding, postgres).all(),
        ["embedding", "embedding_model", "embedding_at", "embedding_hash"]
    );
    let added = vector_add_sql(entity, embedding, postgres, "halfvec(1024)", "TIMESTAMPTZ").unwrap();
    assert_eq!(added.len(), 5);
    assert_eq!(added[0].matches("ADD COLUMN").count(), 4);
    assert!(added[1..].iter().all(|sql| sql.contains("moqui-vector:derived:")));
    assert!(vector_add_sql(entity, embedding, postgres, "halfvec(8); DROP TABLE x", "TIMESTAMPTZ").is_err());
    assert_eq!(
        vector_drop_sql(entity, embedding, postgres),
        "ALTER TABLE \"note\" DROP COLUMN IF EXISTS \"embedding\", DROP COLUMN IF EXISTS \"embedding_model\", \
         DROP COLUMN IF EXISTS \"embedding_at\", DROP COLUMN IF EXISTS \"embedding_hash\""
    );

    let names = VectorIndexNames::of(entity, embedding, postgres);
    assert!(
        names.nearest.starts_with("vec_hnsw_") && names.nearest.len() == 25,
        "{}",
        names.nearest
    );
    assert_ne!(names, VectorIndexNames::of(entity, shape, postgres));
    let indexes = vector_index_sql(entity, embedding, postgres, "halfvec_cosine_ops").unwrap();
    assert_eq!(
        indexes.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(),
        [&names.nearest, &names.pending, &names.model]
    );
    assert_eq!(
        indexes[0].1,
        format!(
            "CREATE INDEX IF NOT EXISTS \"{}\" ON \"note\" USING hnsw (\"embedding\" halfvec_cosine_ops)",
            names.nearest
        )
    );
    assert_eq!(
        indexes[1].1,
        format!(
            "CREATE INDEX IF NOT EXISTS \"{}\" ON \"note\" (\"note_id\") WHERE (\"embedding_at\" IS DISTINCT FROM \
             \"last_updated_stamp\" OR \"embedding_model\" IS NULL)",
            names.pending
        )
    );
    // an application-filled field without an index: only the index of the stamps
    let plain = vector_index_sql(entity, shape, postgres, "vector_cosine_ops").unwrap();
    assert_eq!(plain.len(), 1);
    assert!(plain[0].1.ends_with("ON \"note\" (\"shape_model\")"), "{}", plain[0].1);
    assert!(vector_index_sql(entity, embedding, postgres, "x) ; drop").is_err());

    let query = vector_type_query(entity, embedding, postgres, None);
    assert!(query.sql.contains("AND n.nspname = current_schema()"), "{}", query.sql);
    assert_eq!(query.params.len(), 7);
    let collision = note(&format!(r#"{FILLED}<field name="embeddingModel" type="text-medium"/>"#));
    let (bad, _) = load(&collision).unwrap();
    let bad = bad.entity("test.Note").unwrap();
    assert!(vector_add_sql(
        bad,
        bad.vector("embedding").unwrap(),
        postgres,
        "halfvec(8)",
        "TIMESTAMPTZ"
    )
    .is_err());
}

#[test]
fn a_nearest_select_filters_like_any_select_and_orders_by_distance() {
    let (model, dialects) = load(&note(FILLED)).unwrap();
    let entity = model.entity("test.Note").unwrap();
    let postgres = dialects.get("postgres").unwrap();
    let embedding = entity.vector("embedding").unwrap();
    let nearest = Nearest {
        field: embedding,
        vector_type: "halfvec(3)",
        literal: "[1,0,0]",
        stamp: Some("hash:3"),
        min_score: None,
        limit: 5,
    };
    let fields = [FieldRef::new("noteId"), FieldRef::new("title")];
    let condition = Condition::equals("amount", Value::I64(7));
    let found = select_nearest(entity, postgres, &fields, Some(&condition), &nearest).unwrap();
    assert_eq!(
        found.sql,
        "SELECT \"note_id\" AS \"noteId\", \"title\", (1 - (\"embedding\" <=> CAST(? AS halfvec(3))))::float8 AS \
         \"nearestScore\" FROM \"note\" WHERE \"amount\" = ? AND \"embedding\" IS NOT NULL AND \"embedding_model\" = ? \
         ORDER BY \"embedding\" <=> CAST(? AS halfvec(3)) LIMIT ?"
    );
    assert_eq!(
        found.params,
        [
            Value::string("[1,0,0]"),
            Value::I64(7),
            Value::string("hash:3"),
            Value::string("[1,0,0]"),
            Value::I64(5)
        ]
    );

    // no condition, a least score, and no stamp
    let floor = Nearest {
        stamp: None,
        min_score: Some(0.75),
        ..nearest.clone()
    };
    let found = select_nearest(entity, postgres, &fields, None, &floor).unwrap();
    assert!(
        found.sql.ends_with(
            "FROM \"note\" WHERE \"embedding\" IS NOT NULL AND (\"embedding\" <=> CAST(? AS halfvec(3))) <= ? \
             ORDER BY \"embedding\" <=> CAST(? AS halfvec(3)) LIMIT ?"
        ),
        "{}",
        found.sql
    );
    assert_eq!(found.params[2], Value::F64(0.25));

    // not on a database without the type
    let mysql = dialects.get("mysql8").unwrap();
    let refused = select_nearest(entity, mysql, &fields, None, &nearest)
        .unwrap_err()
        .to_string();
    assert!(refused.contains("pgvector"), "{refused}");
}

#[test]
fn the_job_reads_waiting_rows_and_writes_only_the_vector_columns() {
    let (model, dialects) = load(&note(FILLED)).unwrap();
    let entity = model.entity("test.Note").unwrap();
    let postgres = dialects.get("postgres").unwrap();
    let embedding = entity.vector("embedding").unwrap();

    let changed = select_pending_vectors(entity, embedding, postgres, PendingVectors::Changed, 100).unwrap();
    assert_eq!(
        changed.sql,
        "SELECT \"note_id\" AS \"noteId\", \"title\" AS \"title\", \"body\" AS \"body\", \"last_updated_stamp\" AS \
         \"lastUpdatedStamp\", \"embedding_model\" AS \"vectorModel\", \"embedding_hash\" AS \"vectorHash\" FROM \"note\" \
         WHERE (\"embedding_at\" IS DISTINCT FROM \"last_updated_stamp\" OR \"embedding_model\" IS NULL) LIMIT ?"
    );
    let other = select_pending_vectors(entity, embedding, postgres, PendingVectors::OtherStamp("hash:3"), 100).unwrap();
    assert!(
        other.sql.ends_with(
            "WHERE (\"embedding_model\" < ? OR \"embedding_model\" > ?) AND NOT (\"embedding_at\" IS DISTINCT FROM \
             \"last_updated_stamp\" OR \"embedding_model\" IS NULL) LIMIT ?"
        ),
        "{}",
        other.sql
    );
    assert_eq!(other.params.len(), 3);
    assert!(select_pending_vectors(
        entity,
        entity.vector("shape").unwrap(),
        postgres,
        PendingVectors::Changed,
        1
    )
    .is_err());

    let count = count_pending_vectors(entity, embedding, postgres, PendingVectors::Changed, 1000);
    assert!(
        count
            .sql
            .starts_with("SELECT COUNT(*) AS pending FROM (SELECT 1 FROM \"note\" WHERE ("),
        "{}",
        count.sql
    );
    assert!(count.sql.ends_with(" LIMIT ?) AS waiting"), "{}", count.sql);

    let key = vec![("noteId".to_string(), Value::string("N1"))];
    let write = VectorWrite {
        literal: Some("[1,0,0]"),
        vector_type: "halfvec(3)",
        stamp: Some("hash:3"),
        hash: Some("00ff"),
        at: Value::string("stamp"),
        guard: true,
        scope: None,
    };
    let update = update_vector(entity, embedding, postgres, &key, &write).unwrap();
    assert_eq!(
        update.sql,
        "UPDATE \"note\" SET \"embedding\" = CAST(? AS halfvec(3)), \"embedding_model\" = ?, \"embedding_hash\" = ?, \
         \"embedding_at\" = ? WHERE \"note_id\" = ? AND \"last_updated_stamp\" IS NOT DISTINCT FROM ?"
    );
    assert_eq!(update.params.len(), 6);
    let scope = Condition::equals("title", Value::string("visible"));
    let scoped = VectorWrite {
        scope: Some(&scope),
        guard: false,
        ..write.clone()
    };
    let update = update_vector(entity, embedding, postgres, &key, &scoped).unwrap();
    assert!(update.sql.contains(" AND (\"title\" = ?)"), "{}", update.sql);
    assert_eq!(update.params.last(), Some(&Value::string("visible")));
    // no text to embed: no vector, and the row no longer waits
    let empty = VectorWrite {
        literal: None,
        guard: false,
        ..write.clone()
    };
    let update = update_vector(entity, embedding, postgres, &key, &empty).unwrap();
    assert!(
        update.sql.starts_with("UPDATE \"note\" SET \"embedding\" = NULL, "),
        "{}",
        update.sql
    );
    assert!(update.sql.ends_with("WHERE \"note_id\" = ?"), "{}", update.sql);
    let touch = touch_vector(entity, embedding, postgres, &key, &Value::string("stamp")).unwrap();
    assert_eq!(
        touch.sql,
        "UPDATE \"note\" SET \"embedding_at\" = ? WHERE \"note_id\" = ? AND \"last_updated_stamp\" IS NOT DISTINCT FROM ?"
    );
    // only by the primary key
    let wrong = vec![("title".to_string(), Value::string("x"))];
    assert!(update_vector(entity, embedding, postgres, &wrong, &write).is_err());
}
